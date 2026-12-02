//! Single source of truth for RGE Script API v0 declarations and automatic `rge.d.luau` generation.
//!
//! Every global function exposed by [`crate::bindings`] is described here so generated Luau
//! type definitions (`scripts/types/rge.d.luau`) stay byte-identical with the Rust runtime.

pub const API_VERSION: &str = "rge-script/0.1";

#[derive(Clone, Copy, Debug)]
pub struct ParamSpec {
    pub name: &'static str,
    pub ty: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct FnSpec {
    pub name: &'static str,
    pub doc: &'static str,
    pub params: &'static [ParamSpec],
    pub ret: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub struct NamespaceSpec {
    pub name: &'static str,
    pub doc: &'static str,
    pub functions: &'static [FnSpec],
}

#[derive(Clone, Copy, Debug)]
pub struct TypeAliasSpec {
    pub name: &'static str,
    pub doc: &'static str,
    pub body: &'static str,
}

const fn p(name: &'static str, ty: &'static str) -> ParamSpec {
    ParamSpec { name, ty }
}

pub const TYPE_ALIASES: &[TypeAliasSpec] = &[
    TypeAliasSpec {
        name: "Vec2",
        doc: "2-component numeric tuple `{x, y}`.",
        body: "{ number }",
    },
    TypeAliasSpec {
        name: "Vec3",
        doc: "3-component numeric tuple `{x, y, z}` in world metres (+Y up).",
        body: "{ number }",
    },
    TypeAliasSpec {
        name: "Transform",
        doc: "Entity transform: position (m), Euler rotation_deg `[yaw, pitch, roll]`, and scale.",
        body: "{\n\tposition: Vec3,\n\trotation_deg: Vec3,\n\tscale: Vec3,\n}",
    },
    TypeAliasSpec {
        name: "SpawnDesc",
        doc: "Descriptor passed to `rge.entity.spawn`.",
        body: "{\n\tid: string?,\n\tmodel: string?,\n\tposition: Vec3?,\n\trotation_deg: Vec3?,\n\tscale: Vec3?,\n\tstate: string?,\n}",
    },
    TypeAliasSpec {
        name: "AnimRequest",
        doc: "Clip playback request for `rge.entity.play_anim`.",
        body: "{\n\tclip: string,\n\tspeed: number?,\n\tlooping: boolean?,\n\tfade_s: number?,\n}",
    },
    TypeAliasSpec {
        name: "AttachRequest",
        doc: "Bone-socket attachment descriptor for `rge.entity.attach`.",
        body: "{\n\tsocket: string,\n\tmodel: string,\n\tgrip_pos: Vec3?,\n\tgrip_rot_deg: Vec3?,\n\tgrip_scale: number?,\n}",
    },
    TypeAliasSpec {
        name: "PickHit",
        doc: "Result of picking the scene at a screen pixel.",
        body: "{\n\tobject: string?,\n\tcell: Vec2?,\n\tmin: Vec3,\n\tmax: Vec3,\n}",
    },
    TypeAliasSpec {
        name: "CameraPose",
        doc: "Camera viewpoint in world metres.",
        body: "{\n\teye: Vec3,\n\ttarget: Vec3,\n\tfov_deg: number?,\n\tfocal_length_mm: number?,\n\ttime_of_day: number?,\n}",
    },
    TypeAliasSpec {
        name: "CameraFollowSpec",
        doc: "Actor-following camera rig specification (`orbit` | `chase` | `track`).",
        body: "{\n\tkind: string,\n\tactor: string,\n\tdistance_m: number?,\n\theight_m: number?,\n\tyaw_deg: number?,\n\torbit_deg_s: number?,\n\tlook_ahead_s: number?,\n\teye_m: Vec3?,\n}",
    },
    TypeAliasSpec {
        name: "CameraKey",
        doc: "Single keyframe of a camera sequence.",
        body: "{\n\tt: number,\n\teye: Vec3,\n\ttarget: Vec3,\n\tfocal_length_mm: number?,\n\tfov_deg: number?,\n}",
    },
    TypeAliasSpec {
        name: "TimeInfo",
        doc: "Deterministic simulation clock snapshot.",
        body: "{\n\ttick: number,\n\tseed: number,\n\ttick_hz: number,\n\ttime_s: number,\n\tdt_s: number,\n\tframe: number,\n}",
    },
    TypeAliasSpec {
        name: "RoutineAnchor",
        doc: "Named perch/waypoint anchor for `agf-routine/0.1`.",
        body: "{\n\tposition: Vec3,\n\tyaw_deg: number?,\n}",
    },
    TypeAliasSpec {
        name: "RoutineSegment",
        doc: "One phase of a looping actor routine.",
        body: "{\n\tstate: string,\n\tduration_s: number,\n\tat: string?,\n\tfrom: string?,\n\tto: string?,\n\tpoints: { Vec3 }?,\n\tease: string?,\n}",
    },
    TypeAliasSpec {
        name: "RoutineDesc",
        doc: "Routine trajectory description passed to `rge.geom.compile_routine`.",
        body: "{\n\tschema: string?,\n\tnotes: string?,\n\tanchors: { [string]: RoutineAnchor }?,\n\tsegments: { RoutineSegment },\n\tstart_s: number?,\n\tbank_gain: number?,\n\tmax_bank_deg: number?,\n\tmax_pitch_deg: number?,\n}",
    },
    TypeAliasSpec {
        name: "RoutinePose",
        doc: "Sampled routine pose returned by `rge.geom.sample_routine`.",
        body: "{\n\tposition: Vec3,\n\tyaw: number,\n\tpitch: number,\n\tbank: number,\n\tspeed: number,\n\tsegment: number,\n\tstate: string,\n\tstate_time: number,\n\tstate_u: number,\n}",
    },
    TypeAliasSpec {
        name: "RoutineTimelineItem",
        doc: "Segment timing entry returned by `rge.geom.routine_timeline`.",
        body: "{\n\tstate: string,\n\tstart_s: number,\n\tduration_s: number,\n}",
    },
    TypeAliasSpec {
        name: "MeshBuildSummary",
        doc: "Summary of a procedural mesh built via `rge.geom.build_mesh`.",
        body: "{\n\thandle: string,\n\tsha256: string,\n\ttriangles: number,\n\tbounds_min: Vec3,\n\tbounds_max: Vec3,\n}",
    },
    TypeAliasSpec {
        name: "UiActionEvent",
        doc: "Declarative UI action routed from `rge-ui`.",
        body: "{\n\tkind: string,\n\tid: string?,\n\taction: string?,\n\ttarget: string?,\n\tvisible: boolean?,\n\ttext: string?,\n\tvalue: number?,\n\tchecked: boolean?,\n}",
    },
    TypeAliasSpec {
        name: "AudioPlayOptions",
        doc: "Optional playback parameters for `rge.audio.play`.",
        body: "{\n\tbus: string?,\n\tvolume: number?,\n\tpitch: number?,\n\tlooping: boolean?,\n\tposition: Vec3?,\n}",
    },
    TypeAliasSpec {
        name: "ScriptModule",
        doc: "Hot-reloadable Luau module contract: return `{ state = ..., on_reload = function(old_state) ... end }`.",
        body: "{\n\tstate: { [string]: any }?,\n\ton_init: ((state: any) -> ())?,\n\ton_reload: ((old_state: any) -> any)?,\n\ton_frame: ((dt_s: number, time_s: number, state: any) -> ())?,\n\ton_event: ((name: string, payload: any, state: any) -> ())?,\n\t[string]: any,\n}",
    },
];

pub const TOP_LEVEL_FNS: &[FnSpec] = &[
    FnSpec {
        name: "on_frame",
        doc: "Register a per-frame callback invoked with `(dt_s, time_s)`.",
        params: &[p("callback", "(dt_s: number, time_s: number) -> ()")],
        ret: "number",
    },
    FnSpec {
        name: "off_frame",
        doc: "Unregister a previously registered per-frame callback owned by the current module.",
        params: &[p("id", "number")],
        ret: "boolean",
    },
    FnSpec {
        name: "on_event",
        doc: "Subscribe to a named host or script event.",
        params: &[
            p("event_name", "string"),
            p("callback", "(payload: any) -> ()"),
        ],
        ret: "number",
    },
    FnSpec {
        name: "off_event",
        doc: "Unregister a previously registered event subscription owned by the current module.",
        params: &[p("id", "number")],
        ret: "boolean",
    },
    FnSpec {
        name: "emit",
        doc: "Queue a named event with a JSON-compatible payload for delivery.",
        params: &[p("event_name", "string"), p("payload", "any?")],
        ret: "()",
    },
    FnSpec {
        name: "assert",
        doc: "Assert that `cond` is truthy; raises a deterministic Luau error with `message` otherwise.",
        params: &[p("cond", "any"), p("message", "string?")],
        ret: "()",
    },
    FnSpec {
        name: "assert_eq",
        doc: "Assert structural equality between `actual` and `expected`.",
        params: &[
            p("actual", "any"),
            p("expected", "any"),
            p("message", "string?"),
        ],
        ret: "()",
    },
];

pub const NAMESPACES: &[NamespaceSpec] = &[
    NamespaceSpec {
        name: "time",
        doc: "Deterministic engine clock and frame timing.",
        functions: &[
            FnSpec {
                name: "now",
                doc: "Current simulation time in seconds.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "dt",
                doc: "Delta time of the current step in seconds.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "tick",
                doc: "Current fixed-step tick index from `agf_core::Clock`.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "frame",
                doc: "Current frame counter.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "info",
                doc: "Full clock snapshot `{tick, seed, tick_hz, time_s, dt_s, frame}`.",
                params: &[],
                ret: "TimeInfo",
            },
        ],
    },
    NamespaceSpec {
        name: "input",
        doc: "Player input state (`agf_core::play::input::InputFrame`) and scene picking.",
        functions: &[
            FnSpec {
                name: "held",
                doc: "True while digital `action` is held during the current tick.",
                params: &[p("action", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "pressed",
                doc: "True only on the rising edge when `action` became pressed this tick.",
                params: &[p("action", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "move_xy",
                doc: "Camera-space movement vector `{x, y}` with length <= 1.",
                params: &[],
                ret: "Vec2",
            },
            FnSpec {
                name: "look",
                doc: "Camera turn `{yaw_rad, pitch_rad}` accumulated for this tick.",
                params: &[],
                ret: "Vec2",
            },
            FnSpec {
                name: "zoom",
                doc: "Scroll-wheel zoom delta for this tick.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "pointer",
                doc: "Current pointer pixel position `{x, y}`.",
                params: &[],
                ret: "Vec2",
            },
            FnSpec {
                name: "pick_world",
                doc: "Pick the nearest visible scene shape at pixel `(px, py)` (defaults to current pointer).",
                params: &[p("px", "number?"), p("py", "number?")],
                ret: "PickHit?",
            },
            FnSpec {
                name: "pick_ground",
                doc: "Intersect pixel `(px, py)` with the ground plane `y = 0`, returning `{u, v}` or `nil`.",
                params: &[p("px", "number?"), p("py", "number?")],
                ret: "Vec2?",
            },
        ],
    },
    NamespaceSpec {
        name: "entity",
        doc: "Entity and actor orchestration (spawn, transform, move_to, play_anim, attach).",
        functions: &[
            FnSpec {
                name: "spawn",
                doc: "Spawn a scripted entity/actor and return its id.",
                params: &[p("desc", "SpawnDesc")],
                ret: "string",
            },
            FnSpec {
                name: "despawn",
                doc: "Remove an entity by id; returns true if it existed.",
                params: &[p("id", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "exists",
                doc: "Return true if entity `id` exists.",
                params: &[p("id", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "list",
                doc: "Return sorted list of active entity ids.",
                params: &[],
                ret: "{ string }",
            },
            FnSpec {
                name: "get_transform",
                doc: "Get entity transform `{position, rotation_deg, scale}`, or `nil` if missing.",
                params: &[p("id", "string")],
                ret: "Transform?",
            },
            FnSpec {
                name: "set_transform",
                doc: "Set position, rotation_deg, and optional scale on entity `id`.",
                params: &[
                    p("id", "string"),
                    p("position", "Vec3"),
                    p("rotation_deg", "Vec3?"),
                    p("scale", "Vec3?"),
                ],
                ret: "()",
            },
            FnSpec {
                name: "set_routine_pose",
                doc: "Sample a compiled routine, apply its pose and state to the entity, and retain its trajectory for camera look-ahead.",
                params: &[p("id", "string"), p("handle", "string"), p("t", "number")],
                ret: "RoutinePose",
            },
            FnSpec {
                name: "move_to",
                doc: "Move entity `id` toward `target` at `speed_mps` metres/second across ticks.",
                params: &[p("id", "string"), p("target", "Vec3"), p("speed_mps", "number")],
                ret: "()",
            },
            FnSpec {
                name: "play_anim",
                doc: "Request animation clip playback on entity `id`.",
                params: &[p("id", "string"), p("req", "AnimRequest")],
                ret: "()",
            },
            FnSpec {
                name: "stop_anim",
                doc: "Stop active animation clip playback on entity `id`.",
                params: &[p("id", "string")],
                ret: "()",
            },
            FnSpec {
                name: "attach",
                doc: "Attach a prop model to a named bone socket on entity `id`.",
                params: &[p("id", "string"), p("req", "AttachRequest")],
                ret: "()",
            },
            FnSpec {
                name: "detach",
                doc: "Detach any prop from `socket` on entity `id`; returns true if removed.",
                params: &[p("id", "string"), p("socket", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "set_state",
                doc: "Set the logical motion state (e.g. `perch`, `takeoff`, `flap`, `glide`, `dive`, `land`) consumed by Rust physics drivers.",
                params: &[p("id", "string"), p("state", "string")],
                ret: "()",
            },
            FnSpec {
                name: "get_state",
                doc: "Get the current logical motion state of entity `id`.",
                params: &[p("id", "string")],
                ret: "string?",
            },
        ],
    },
    NamespaceSpec {
        name: "camera",
        doc: "Camera viewpoints, interpolation, actor follow rigs, and keyframed sequences.",
        functions: &[
            FnSpec {
                name: "get",
                doc: "Get camera pose by name (or active camera when omitted).",
                params: &[p("name", "string?")],
                ret: "CameraPose?",
            },
            FnSpec {
                name: "set",
                doc: "Set/create camera `name` with `pose` and make it active.",
                params: &[p("name", "string"), p("pose", "CameraPose")],
                ret: "()",
            },
            FnSpec {
                name: "lerp",
                doc: "Linearly interpolate between two camera poses at `alpha` in `[0, 1]`.",
                params: &[p("a", "CameraPose"), p("b", "CameraPose"), p("alpha", "number")],
                ret: "CameraPose",
            },
            FnSpec {
                name: "follow",
                doc: "Bind the active camera to follow an actor (`orbit`, `chase`, or `track`).",
                params: &[p("spec", "CameraFollowSpec")],
                ret: "()",
            },
            FnSpec {
                name: "clear_follow",
                doc: "Detach the active camera from any follow rig.",
                params: &[],
                ret: "()",
            },
            FnSpec {
                name: "define_sequence",
                doc: "Register a named keyframed camera sequence (centripetal Catmull-Rom).",
                params: &[p("name", "string"), p("keys", "{ CameraKey }")],
                ret: "()",
            },
            FnSpec {
                name: "sample_sequence",
                doc: "Sample a registered camera sequence `name` at time `t` seconds.",
                params: &[p("name", "string"), p("t", "number")],
                ret: "CameraPose",
            },
        ],
    },
    NamespaceSpec {
        name: "world",
        doc: "World JSON field read/write via RFC 6901 JSON Pointers and time-of-day control.",
        functions: &[
            FnSpec {
                name: "get",
                doc: "Read a value from the world document using a JSON Pointer (e.g. `/clouds/coverage`).",
                params: &[p("pointer", "string")],
                ret: "any",
            },
            FnSpec {
                name: "set",
                doc: "Write a value into the world document at JSON Pointer `pointer` (forbids root overwrites and read-only `/replica`); increments revision.",
                params: &[p("pointer", "string"), p("value", "any")],
                ret: "number",
            },
            FnSpec {
                name: "revision",
                doc: "Monotonic mutation counter incremented on every `rge.world.set`.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "time_of_day",
                doc: "Current world time of day in hours `[0, 24)`.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "set_time_of_day",
                doc: "Set world time of day in hours (wrapped into `[0, 24)`).",
                params: &[p("hours", "number")],
                ret: "()",
            },
            FnSpec {
                name: "set_hour",
                doc: "Set continuous 24h world clock hour (wrapped into `[0, 24)`).",
                params: &[p("hours", "number")],
                ret: "()",
            },
            FnSpec {
                name: "day_cycle",
                doc: "Current 24h day-night cycle duration in seconds (`0` = paused).",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "set_day_cycle",
                doc: "Set 24h day-night cycle duration in seconds (`0` pauses automatic progression).",
                params: &[p("day_length_s", "number")],
                ret: "()",
            },
            FnSpec {
                name: "season",
                doc: "Current cardinal season name (`spring` | `summer` | `autumn` | `winter`).",
                params: &[],
                ret: "string",
            },
            FnSpec {
                name: "season_phase",
                doc: "Current continuous four-season phase in `[0, 4)` (`0=spring`, `1=summer`, `2=autumn`, `3=winter`).",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "set_season",
                doc: "Switch the global four-season system to a named season (`spring` | `summer` | `autumn` | `winter`).",
                params: &[p("season", "string")],
                ret: "()",
            },
            FnSpec {
                name: "set_season_phase",
                doc: "Smoothly set the continuous seasonal phase (wrapped into `[0, 4)`).",
                params: &[p("phase", "number")],
                ret: "()",
            },
            FnSpec {
                name: "set_season_cycle",
                doc: "Set the full four-season real-time cycle duration in seconds (`0` disables automatic cycling).",
                params: &[p("cycle_length_s", "number")],
                ret: "()",
            },
        ],
    },
    NamespaceSpec {
        name: "geom",
        doc: "Rust procedural geometry (`agf-assets::mesh_gen`) and spline/routine kinematics (`agf-core::routine`).",
        functions: &[
            FnSpec {
                name: "build_mesh",
                doc: "Build a procedural GLB mesh from a `MeshRecipe` table via `agf_assets::mesh_gen::build_glb`.",
                params: &[p("recipe", "{ [string]: any }")],
                ret: "MeshBuildSummary",
            },
            FnSpec {
                name: "preset_mesh",
                doc: "Build a built-in procedural mesh preset (`brazier` | `pillar` | `obelisk` | `slab`).",
                params: &[p("preset", "string"), p("size", "number?")],
                ret: "MeshBuildSummary",
            },
            FnSpec {
                name: "free_mesh",
                doc: "Release a compiled procedural mesh handle and reclaim host GLB memory.",
                params: &[p("handle", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "compile_routine",
                doc: "Compile an `agf-routine/0.1` descriptor into an arc-length-parameterised Rust routine handle.",
                params: &[p("desc", "RoutineDesc")],
                ret: "string",
            },
            FnSpec {
                name: "free_routine",
                doc: "Release a compiled routine handle from the host registry.",
                params: &[p("handle", "string")],
                ret: "boolean",
            },
            FnSpec {
                name: "sample_routine",
                doc: "Evaluate a compiled routine handle at world time `t` (seconds), returning `RoutinePose`.",
                params: &[p("handle", "string"), p("t", "number")],
                ret: "RoutinePose",
            },
            FnSpec {
                name: "routine_period",
                doc: "Total loop duration in seconds of a compiled routine handle.",
                params: &[p("handle", "string")],
                ret: "number",
            },
            FnSpec {
                name: "routine_timeline",
                doc: "Ordered `{state, start_s, duration_s}` entries for a compiled routine handle.",
                params: &[p("handle", "string")],
                ret: "{ RoutineTimelineItem }",
            },
            FnSpec {
                name: "catmull_rom",
                doc: "Evaluate centripetal Catmull-Rom through `{p0, p1, p2, p3}` at `u` in `[0, 1]`.",
                params: &[
                    p("p0", "Vec3"),
                    p("p1", "Vec3"),
                    p("p2", "Vec3"),
                    p("p3", "Vec3"),
                    p("u", "number"),
                ],
                ret: "Vec3",
            },
            FnSpec {
                name: "distance",
                doc: "Euclidean distance in metres between two `Vec3` points.",
                params: &[p("a", "Vec3"), p("b", "Vec3")],
                ret: "number",
            },
            FnSpec {
                name: "lerp3",
                doc: "Linear interpolation between two `Vec3` points at `t`.",
                params: &[p("a", "Vec3"), p("b", "Vec3"), p("t", "number")],
                ret: "Vec3",
            },
        ],
    },
    NamespaceSpec {
        name: "ui",
        doc: "Declarative UI state, patches, toasts, and `UiAction` event bridge (`rge-ui`).",
        functions: &[
            FnSpec {
                name: "set_data",
                doc: "Set a bound UI data key (`UiEngine::set_data`).",
                params: &[p("key", "string"), p("value", "any")],
                ret: "()",
            },
            FnSpec {
                name: "get_data",
                doc: "Read a bound UI data key.",
                params: &[p("key", "string")],
                ret: "any",
            },
            FnSpec {
                name: "set_text",
                doc: "Queue a `UiPatch::SetText` update for node `id`.",
                params: &[p("id", "string"), p("text", "string")],
                ret: "()",
            },
            FnSpec {
                name: "set_visible",
                doc: "Queue a `UiPatch::SetVisible` update for node `id`.",
                params: &[p("id", "string"), p("visible", "boolean")],
                ret: "()",
            },
            FnSpec {
                name: "toast",
                doc: "Push a timed toast notification.",
                params: &[p("text", "string"), p("duration_s", "number?")],
                ret: "()",
            },
            FnSpec {
                name: "emit_action",
                doc: "Emit a semantic UI click action `{id, action}`.",
                params: &[p("id", "string"), p("action", "string?")],
                ret: "()",
            },
            FnSpec {
                name: "poll_actions",
                doc: "Drain pending incoming `UiAction` events delivered from the UI host.",
                params: &[],
                ret: "{ UiActionEvent }",
            },
        ],
    },
    NamespaceSpec {
        name: "audio",
        doc: "Deterministic audio command queue (engine-owned playback).",
        functions: &[
            FnSpec {
                name: "play",
                doc: "Queue playback of sound `clip_id` and return a numeric voice handle.",
                params: &[p("clip_id", "string"), p("opts", "AudioPlayOptions?")],
                ret: "number",
            },
            FnSpec {
                name: "stop",
                doc: "Queue stopping a previously spawned voice handle.",
                params: &[p("handle", "number")],
                ret: "()",
            },
            FnSpec {
                name: "set_bus_volume",
                doc: "Set linear volume `[0, 2]` on a mixer bus (e.g. `master`, `sfx`, `music`).",
                params: &[p("bus", "string"), p("volume", "number")],
                ret: "()",
            },
            FnSpec {
                name: "bus_volume",
                doc: "Read the current volume of mixer bus `bus` (default `1.0`).",
                params: &[p("bus", "string")],
                ret: "number",
            },
        ],
    },
    NamespaceSpec {
        name: "log",
        doc: "Structured host logging (captured deterministically for tests and diagnostics).",
        functions: &[
            FnSpec {
                name: "debug",
                doc: "Emit a debug-level log line.",
                params: &[p("message", "string")],
                ret: "()",
            },
            FnSpec {
                name: "info",
                doc: "Emit an info-level log line.",
                params: &[p("message", "string")],
                ret: "()",
            },
            FnSpec {
                name: "warn",
                doc: "Emit a warning-level log line.",
                params: &[p("message", "string")],
                ret: "()",
            },
            FnSpec {
                name: "error",
                doc: "Emit an error-level log line.",
                params: &[p("message", "string")],
                ret: "()",
            },
        ],
    },
    NamespaceSpec {
        name: "rng",
        doc: "Engine-seeded deterministic PRNG (Xoshiro256** seeded by `agf_core::Clock`).",
        functions: &[
            FnSpec {
                name: "seed",
                doc: "Return the active engine RNG seed.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "next_u32",
                doc: "Return next deterministic 32-bit unsigned integer.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "next_f32",
                doc: "Return next deterministic float in `[0, 1)`.",
                params: &[],
                ret: "number",
            },
            FnSpec {
                name: "range",
                doc: "Return uniform deterministic float in `[lo, hi)`.",
                params: &[p("lo", "number"), p("hi", "number")],
                ret: "number",
            },
            FnSpec {
                name: "int",
                doc: "Return uniform deterministic integer in `[lo, hi]` (inclusive).",
                params: &[p("lo", "number"), p("hi", "number")],
                ret: "number",
            },
        ],
    },
];

/// Generate strict Luau ambient type definitions (`rge.d.luau`) directly from Rust API declarations.
pub fn generate_luau_defs() -> String {
    let mut out = String::with_capacity(8192);
    out.push_str("--!strict\n");
    out.push_str("-- AUTO-GENERATED by `rge-script` (`crates/rge-script/src/api_schema.rs`).\n");
    out.push_str("-- Schema: rge-script/0.1 — DO NOT EDIT BY HAND.\n");
    out.push_str("-- Regenerate with: `cargo run -p rge-script --bin gen_luau_defs`\n\n");

    for alias in TYPE_ALIASES {
        out.push_str("--- ");
        out.push_str(alias.doc);
        out.push('\n');
        out.push_str("export type ");
        out.push_str(alias.name);
        out.push_str(" = ");
        out.push_str(alias.body);
        out.push_str("\n\n");
    }

    for ns in NAMESPACES {
        let type_name = namespace_type_name(ns.name);
        out.push_str("--- ");
        out.push_str(ns.doc);
        out.push('\n');
        out.push_str("export type ");
        out.push_str(&type_name);
        out.push_str(" = {\n");
        for f in ns.functions {
            out.push_str("\t--- ");
            out.push_str(f.doc);
            out.push('\n');
            out.push('\t');
            out.push_str(f.name);
            out.push_str(": (");
            write_params(&mut out, f.params);
            out.push_str(") -> ");
            out.push_str(f.ret);
            out.push_str(",\n");
        }
        out.push_str("}\n\n");
    }

    out.push_str("--- Root RGE scripting API table injected into every sandboxed module.\n");
    out.push_str("export type RgeApi = {\n");
    out.push_str("\tapi_version: string,\n");
    for f in TOP_LEVEL_FNS {
        out.push_str("\t--- ");
        out.push_str(f.doc);
        out.push('\n');
        out.push('\t');
        out.push_str(f.name);
        out.push_str(": (");
        write_params(&mut out, f.params);
        out.push_str(") -> ");
        out.push_str(f.ret);
        out.push_str(",\n");
    }
    for ns in NAMESPACES {
        out.push('\t');
        out.push_str(ns.name);
        out.push_str(": ");
        out.push_str(&namespace_type_name(ns.name));
        out.push_str(",\n");
    }
    out.push_str("}\n\n");

    out.push_str("--- Runtime host binding returned by `local rge = require(\"@rge\")`.\n");
    out.push_str("--- At runtime `rge` is also injected as a frozen read-only global.\n");
    out.push_str("return (nil :: any) :: RgeApi\n");
    out
}

fn namespace_type_name(name: &str) -> String {
    let mut chars = name.chars();
    let first = chars
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or_default();
    let rest: String = chars.collect();
    format!("Rge{first}{rest}Api")
}

fn write_params(out: &mut String, params: &[ParamSpec]) {
    for (i, param) in params.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        out.push_str(param.name);
        out.push_str(": ");
        out.push_str(param.ty);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_defs_cover_all_namespaces_and_top_level() {
        let defs = generate_luau_defs();
        assert!(defs.starts_with("--!strict\n"));
        assert!(defs.contains("return (nil :: any) :: RgeApi"));
        for ns in NAMESPACES {
            assert!(defs.contains(&format!("\t{}: ", ns.name)));
            for f in ns.functions {
                assert!(defs.contains(&format!("\t{}: (", f.name)));
            }
        }
        for f in TOP_LEVEL_FNS {
            assert!(defs.contains(&format!("\t{}: (", f.name)));
        }
    }
}
