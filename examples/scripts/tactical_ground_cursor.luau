--!strict
-- A HUD-only decision. Rust supplies a current reachable ground hover and owns input and drawing.
type GroundHover = {
    selected_actor_ids: { string },
    walk_mode: boolean,
    distance_m: number,
    run_threshold_m: number,
}
type GroundStyle = "walk" | "run"

local function ground_style(hover: GroundHover): GroundStyle
    if hover.walk_mode or hover.distance_m <= hover.run_threshold_m then
        return "walk"
    end
    return "run"
end

return { ground_style = ground_style }
