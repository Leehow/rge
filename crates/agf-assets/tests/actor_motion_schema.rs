use agf_core::actor_motion::MotionDesc;
use serde_json::{Value, json};

#[test]
fn actor_motion_schema_accepts_optional_perch_actions() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/agf-actor-motion-v0.1.schema.json"
    ))
    .unwrap();
    let validator = jsonschema::options().build(&schema).unwrap();
    let validate_motion = |value: Value| -> MotionDesc {
        validator
            .validate(&value)
            .unwrap_or_else(|err| panic!("{value}: {err}"));
        serde_json::from_value(value).unwrap()
    };

    for value in [json!({}), json!({"perch_actions": []})] {
        assert!(validate_motion(value).perch_actions.is_empty());
    }

    let motion = validate_motion(json!({
        "flight": {},
        "perch_actions": [
            {"clip": "head_scratch_r7", "at_s": 0},
            {"clip": "acts/scratch.json", "at_s": 2.5, "fade_in_s": 0, "fade_out_s": 0.2, "speed": 1.5}
        ]
    }));
    let [minimal, explicit] = motion.perch_actions.as_slice() else {
        panic!("expected two perch actions");
    };
    assert_eq!(minimal.clip, "head_scratch_r7");
    assert_eq!(minimal.at_s, 0.0);
    assert_eq!(
        (minimal.fade_in_s, minimal.fade_out_s, minimal.speed),
        (0.35, 0.35, 1.0)
    );
    assert_eq!(explicit.clip, "acts/scratch.json");
    assert_eq!(explicit.at_s, 2.5);
    assert_eq!(
        (explicit.fade_in_s, explicit.fade_out_s, explicit.speed),
        (0.0, 0.2, 1.5)
    );
    let serialized = serde_json::to_value(motion).unwrap();
    validator
        .validate(&json!({"perch_actions": serialized["perch_actions"]}))
        .expect("serialized perch actions must validate");

    for invalid in [json!(null), json!({}), json!("head_scratch_r7")] {
        assert!(!validator.is_valid(&json!({"perch_actions": invalid})));
    }
    for invalid in [
        json!({"at_s": 0}),
        json!({"clip": "head_scratch_r7"}),
        json!({"clip": 0, "at_s": 0}),
        json!({"clip": "head_scratch_r7", "at_s": "0"}),
        json!({"clip": "head_scratch_r7", "at_s": -0.1}),
        json!({"clip": "head_scratch_r7", "at_s": 0, "fade_in_s": -0.1}),
        json!({"clip": "head_scratch_r7", "at_s": 0, "fade_out_s": -0.1}),
        json!({"clip": "head_scratch_r7", "at_s": 0, "speed": 0}),
        json!({"clip": "head_scratch_r7", "at_s": 0, "start_s": 0}),
    ] {
        let motion = json!({"perch_actions": [invalid]});
        assert!(!validator.is_valid(&motion), "schema accepted {motion}");
    }
}
