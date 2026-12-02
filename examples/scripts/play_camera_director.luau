--!strict
-- The lists contain resolved camera IDs in authored order; slots are one-based.
-- Return a choice, never a camera pose. Rust owns the actual view and collision.
type Choice = { mode: "player" } | { mode: "follow" | "cinematic", slot: number, id: string }
type PlayBatch = {
	tick: number,
	pressed: { string },
	active: Choice,
	follow: { string },
	cinematic: { string },
}

local function player(): Choice
	return { mode = "player" }
end

local function choose_camera(batch: PlayBatch): Choice
	local active = batch.active
	for _, action in ipairs(batch.pressed) do
		if action == "toggle_camera" then
			local slot = if active.mode == "follow" then (active.slot or 0) + 1 else 1
			local id = batch.follow[slot]
			if (active.mode == "player" or active.mode == "follow") and id ~= nil then
				active = { mode = "follow", slot = slot, id = id }
			else
				active = player()
			end
		elseif action == "cycle_cinematic" then
			local slot = if active.mode == "cinematic" then (active.slot or 0) + 1 else 1
			local id = batch.cinematic[slot]
			if id ~= nil then
				active = { mode = "cinematic", slot = slot, id = id }
			elseif active.mode == "cinematic" then
				active = player()
			end
		end
	end
	return active
end

return { choose_camera = choose_camera }
