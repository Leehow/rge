#![recursion_limit = "256"]

use agf_assets::project_assets::{LOCK_SCHEMA, Lockfile};
use serde_json::{Value, json};

fn build_validator() -> jsonschema::Validator {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/rge-project-assets-v0.2.schema.json"
    ))
    .expect("valid v0.2 project-assets schema JSON");
    jsonschema::options()
        .build(&schema)
        .expect("build v0.2 project-assets validator")
}

#[test]
fn project_assets_v0_2_schema_validates_example_world_lockfile() {
    let validator = build_validator();
    let doc: Value = serde_json::from_str(include_str!("../../../examples/worlds/assets.lock.json"))
        .expect("valid example lockfile JSON");
    validator
        .validate(&doc)
        .unwrap_or_else(|err| panic!("examples/worlds/assets.lock.json failed schema: {err}"));

    let lock: Lockfile = serde_json::from_value(doc).expect("deserialize example Lockfile");
    assert_eq!(lock.schema, LOCK_SCHEMA);
    assert_eq!(lock.asset_dir, ".assets");
    assert!(!lock.assets.is_empty(), "example lockfile should list locked assets");
    assert!(!lock.packs.is_empty(), "example lockfile should list locked packs");
}

#[test]
fn project_assets_v0_2_schema_accepts_minimal_and_full_lockfiles_and_rejects_invalid() {
    let validator = build_validator();
    let validate_lock = |value: Value| -> Lockfile {
        validator
            .validate(&value)
            .unwrap_or_else(|err| panic!("{value}: {err}"));
        serde_json::from_value(value).unwrap()
    };

    let minimal = validate_lock(json!({
        "schema": LOCK_SCHEMA,
        "assets": {}
    }));
    assert_eq!(minimal.schema, LOCK_SCHEMA);
    assert_eq!(minimal.asset_dir, ".assets");
    assert!(minimal.note.is_empty());
    assert!(minimal.assets.is_empty());
    assert!(minimal.packs.is_empty());
    assert!(minimal.sets.is_empty());

    let sha = "a".repeat(64);
    let full = validate_lock(json!({
        "schema": LOCK_SCHEMA,
        "asset_dir": ".assets",
        "note": "fixture lockfile",
        "assets": {
            "oak": {
                "role": "tree:oak",
                "also_roles": ["tree:deciduous"],
                "license": "CC0-1.0",
                "source": "https://example.invalid/oak",
                "author": "fixture",
                "imported": "2026-11-30T00:00:00Z",
                "input": {
                    "entry": "oak.gltf",
                    "files": {
                        "oak.gltf": {
                            "from": "https://example.invalid/oak.gltf",
                            "sha256": sha,
                            "bytes": 12
                        }
                    },
                    "alpha": {
                        "leaf.jpg": "leaf_alpha.png"
                    }
                },
                "processing": {"tool": "asset-import 0.1"},
                "validation": {"violations": []},
                "generated_from": {"generator": "fixture"},
                "library": {
                    "source": "project-import",
                    "source_url": "https://example.invalid/oak",
                    "license": "CC0-1.0",
                    "author": "fixture",
                    "name": "oak",
                    "dimensions_m": [4.0, 8.0, 4.0],
                    "polycount": 1000,
                    "resolution": "1k",
                    "gltf": "oak.gltf",
                    "tags": ["tree"],
                    "extensions_used": [],
                    "alpha_mask": null,
                    "max_texture_px": 1024,
                    "sockets": {
                        "perch": {
                            "bone": "Crown",
                            "translation": [0.0, 1.0, 0.0],
                            "rotation_deg": [0.0, 0.0, 0.0],
                            "scale": 1.0
                        }
                    },
                    "grip": {
                        "translation": [0.0, 0.0, 0.0],
                        "rotation_deg": [0.0, 0.0, 0.0],
                        "scale": 1.0
                    },
                    "anchors": [
                        {
                            "name": "ridge",
                            "position": [0.0, 8.0, 0.0],
                            "normal": [0.0, 1.0, 0.0]
                        }
                    ],
                    "files": {
                        "oak.gltf": {"sha256": sha, "bytes": 12},
                        "imp_albedo.png": {"sha256": sha, "bytes": 64},
                        "imp_nd.png": {"sha256": sha, "bytes": 64}
                    },
                    "roles": ["tree:oak", "tree:deciduous"],
                    "variants": [
                        {
                            "name": "v0",
                            "lods": [{"node": "v0_lod0", "triangles": 1000}],
                            "impostor": {
                                "albedo": "imp_albedo.png",
                                "normal_depth": "imp_nd.png",
                                "frames": 8,
                                "frame_px": 128,
                                "bake_version": 1,
                                "center": [0.0, 4.0, 0.0],
                                "radius": 4.5
                            }
                        }
                    ],
                    "wind": "uv1y-height-radial-fallback",
                    "weather_masks": {"carrier": "COLOR_0", "height_ref_m": 2.5},
                    "weather_protect": ["glass"],
                    "processed": {"tool": "asset-import 0.1"}
                }
            }
        },
        "packs": {
            "pack:vegetation@0.1.0": {
                "from": "packs/vegetation-0.1.0",
                "path": "packs/vegetation-0.1.0",
                "pack_sha256": sha,
                "bytes": 4096
            }
        },
        "sets": {
            "source_a:stone": {
                "license": "CC0-1.0",
                "maps": {"diff": {"sha256": sha}}
            }
        },
        "tool_runs": {
            "blender:job:0123456789ab": {
                "tool": "blender",
                "cache_key": "0123456789ab"
            }
        }
    }));
    assert_eq!(full.assets.len(), 1);
    assert_eq!(full.packs.len(), 1);
    assert_eq!(full.sets.len(), 1);
    assert_eq!(full.packs["pack:vegetation@0.1.0"].bytes, 4096);

    let minimal_asset = json!({
        "role": "prop:crate",
        "license": "CC0-1.0",
        "source": "https://example.invalid/crate",
        "imported": "2026-11-30T00:00:00Z",
        "input": {"entry": "crate.gltf", "files": {}},
        "processing": {"tool": "test"},
        "library": {
            "source": "project-import",
            "source_url": "https://example.invalid/crate",
            "license": "CC0-1.0",
            "author": "",
            "gltf": "crate.gltf",
            "files": {}
        }
    });

    for invalid in [
        json!({"schema": "rge-project-assets/0.1", "assets": {}}),
        json!({"schema": LOCK_SCHEMA}),
        json!({"schema": LOCK_SCHEMA, "assets": {}, "unknown_top": true}),
        json!({
            "schema": LOCK_SCHEMA,
            "assets": {},
            "packs": {
                "vegetation": {
                    "from": "packs/v", "path": "packs/v", "pack_sha256": sha, "bytes": 0
                }
            }
        }),
        json!({
            "schema": LOCK_SCHEMA,
            "assets": {},
            "packs": {
                "pack:v@0.1.0": {
                    "from": "packs/v", "path": "packs/v", "pack_sha256": "deadbeef", "bytes": 0
                }
            }
        }),
        json!({
            "schema": LOCK_SCHEMA,
            "assets": {},
            "packs": {
                "pack:v@0.1.0": {
                    "from": "packs/v", "path": "packs/v", "pack_sha256": sha, "bytes": -1
                }
            }
        }),
        json!({
            "schema": LOCK_SCHEMA,
            "assets": {},
            "packs": {
                "pack:v@0.1.0": {
                    "from": "packs/v", "path": "packs/v", "pack_sha256": sha, "bytes": 0, "extra": 1
                }
            }
        }),
    ] {
        assert!(!validator.is_valid(&invalid), "schema accepted {invalid}");
    }

    for (field, value) in [
        ("role", json!("invalid-role")),
        ("license", json!("   ")),
        ("source", json!("")),
        ("extra", json!(1)),
    ] {
        let mut bad_asset = minimal_asset.clone();
        bad_asset[field] = value;
        let doc = json!({"schema": LOCK_SCHEMA, "assets": {"crate": bad_asset}});
        assert!(!validator.is_valid(&doc), "schema accepted bad asset {doc}");
    }
}
