--!strict
-- Castle-dragon routine orchestration in Luau (ARCH-M2 example).
--
-- Orchestrates the 94-second castle dragon patrol loop (perch on keep_roof -> takeoff ->
-- climb/flap -> high glide -> dive -> low valley pass -> landing flare) in Luau while keeping
-- spline kinematics and winged flight physics (`agf_core::flight::FlightDriver`) in Rust.
--
-- Supports hot reload via `{ state, on_reload(old_state) }` and aligns frame-by-frame with
-- `examples/worlds/castle-dragon.routine.json`.

local rge = require("@rge")

type Vec3 = rge.Vec3
type RoutineDesc = rge.RoutineDesc
type RoutinePose = rge.RoutinePose
type RoutineTimelineItem = rge.RoutineTimelineItem

export type DragonOrchestratorState = {
	actor_id: string,
	routine_handle: string,
	period_s: number,
	active_segment: number,
	active_state: string,
	transitions: number,
	reload_count: number,
	last_time_s: number,
}

local ROUTINE_DESC: RoutineDesc = {
	schema = "agf-routine/0.1",
	notes = "Castle dragon loop orchestrated in Luau; flight physics stays in Rust.",
	anchors = {
		keep_roof = {
			position = { 34.5, 20.6, -18.5 },
			yaw_deg = -23.8,
		},
	},
	segments = {
		{
			state = "perch",
			duration_s = 18,
			at = "keep_roof",
		},
		{
			state = "takeoff",
			duration_s = 6,
			from = "keep_roof",
			points = {
				{ 48, 34, -34 },
			},
			ease = "in",
		},
		{
			state = "flap",
			duration_s = 24,
			points = {
				{ 48, 34, -34 },
				{ 140, 220, -180 },
				{ 300, 700, -260 },
				{ 360, 1250, -120 },
				{ 300, 1650, 60 },
			},
		},
		{
			state = "glide",
			duration_s = 16,
			points = {
				{ 300, 1650, 60 },
				{ 120, 1900, 260 },
				{ -160, 1950, 120 },
				{ -240, 1920, -200 },
				{ 0, 1880, -420 },
				{ 220, 1800, -300 },
			},
		},
		{
			state = "dive",
			duration_s = 12,
			points = {
				{ 220, 1800, -300 },
				{ 180, 900, -100 },
				{ 80, 250, 80 },
				{ 30, 60, 90 },
			},
		},
		{
			state = "flap",
			duration_s = 8,
			points = {
				{ 30, 60, 90 },
				{ 12, 27, 48 },
				{ 0, 25, 20 },
				{ 14, 30, -8 },
			},
		},
		{
			state = "land",
			duration_s = 10,
			points = {
				{ 14, 30, -8 },
				{ 26, 31, -15 },
			},
			to = "keep_roof",
			ease = "out",
		},
	},
}

local function ensure_actor(actor_id: string)
	if not rge.entity.exists(actor_id) then
		rge.entity.spawn({
			id = actor_id,
			model = "wyvern_rig_4k.glb",
			position = { 34.5, 20.6, -18.5 },
			rotation_deg = { -23.8, 0.0, 0.0 },
			scale = { 1.0, 1.0, 1.0 },
			state = "perch",
		})
	end
end

local function trigger_transition_cues(prev_state: string, next_state: string, segment: number, time_s: number, pos: Vec3)
	rge.emit("dragon.state_changed", {
		from = prev_state,
		to = next_state,
		segment = segment,
		time_s = time_s,
	})
	rge.ui.set_data("dragon.state", next_state)
	rge.ui.set_data("dragon.segment", segment)

	if next_state == "takeoff" then
		rge.audio.play("dragon_takeoff", { bus = "sfx", volume = 0.9, position = pos })
	elseif next_state == "dive" then
		rge.audio.play("dragon_dive_whoosh", { bus = "sfx", volume = 0.85, position = pos })
	elseif next_state == "land" then
		rge.audio.play("dragon_land_flare", { bus = "sfx", volume = 0.8, position = pos })
	end
end

export type DragonModule = {
	state: DragonOrchestratorState,
	on_init: (state: DragonOrchestratorState) -> (),
	on_reload: (old_state: DragonOrchestratorState) -> DragonOrchestratorState,
	on_frame: (dt_s: number, time_s: number, state: DragonOrchestratorState) -> (),
	sample: (t: number) -> RoutinePose,
	period: () -> number,
	timeline: () -> { RoutineTimelineItem },
}

local M: DragonModule
M = {
	state = {
		actor_id = "dragon",
		routine_handle = "",
		period_s = 0.0,
		active_segment = 1,
		active_state = "perch",
		transitions = 0,
		reload_count = 0,
		last_time_s = 0.0,
	},
	on_init = function(st: DragonOrchestratorState)
		local handle = rge.geom.compile_routine(ROUTINE_DESC)
		st.routine_handle = handle
		st.period_s = rge.geom.routine_period(handle)
		ensure_actor(st.actor_id)
		rge.ui.set_data("dragon.state", st.active_state)
		rge.log.info("castle_dragon_routine initialized (period=" .. tostring(st.period_s) .. "s)")
	end,
	on_reload = function(old_state: DragonOrchestratorState): DragonOrchestratorState
		if old_state.routine_handle ~= nil and old_state.routine_handle ~= "" then
			rge.geom.free_routine(old_state.routine_handle)
		end
		local handle = rge.geom.compile_routine(ROUTINE_DESC)
		local period_s = rge.geom.routine_period(handle)
		local actor_id = old_state.actor_id or "dragon"
		ensure_actor(actor_id)
		local next_state: DragonOrchestratorState = {
			actor_id = actor_id,
			routine_handle = handle,
			period_s = period_s,
			active_segment = old_state.active_segment or 1,
			active_state = old_state.active_state or "perch",
			transitions = old_state.transitions or 0,
			reload_count = (old_state.reload_count or 0) + 1,
			last_time_s = old_state.last_time_s or 0.0,
		}
		rge.log.info("castle_dragon_routine reloaded #" .. tostring(next_state.reload_count))
		return next_state
	end,
	on_frame = function(_dt_s: number, time_s: number, st: DragonOrchestratorState)
		local pose = rge.entity.set_routine_pose(st.actor_id, st.routine_handle, time_s)

		if pose.segment ~= st.active_segment or pose.state ~= st.active_state then
			local prev = st.active_state
			st.active_segment = pose.segment
			st.active_state = pose.state
			st.transitions += 1
			trigger_transition_cues(prev, pose.state, pose.segment, time_s, pose.position)
		end
		st.last_time_s = time_s
	end,
	sample = function(t: number): RoutinePose
		return rge.geom.sample_routine(M.state.routine_handle, t)
	end,
	period = function(): number
		return M.state.period_s
	end,
	timeline = function(): { RoutineTimelineItem }
		return rge.geom.routine_timeline(M.state.routine_handle)
	end,
}

return M
