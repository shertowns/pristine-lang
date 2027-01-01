-- Input belongs to the underlying Humanoid in this test world. Keep the
-- analog magnitude even though MoveDirection is a unit vector or zero.
local moveInputs: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
local function luneMovement(raw: any, name: string, ...: any): any
    if name ~= "Move" then
        local input = moveInputs[raw]
        if input == nil then return luneRobloxHost().Vector3.zero end
        if name == "MoveDirection" then return input.Unit end
        return input * raw.WalkSpeed
    end
    local direction, relativeToCamera = ...
    if relativeToCamera then
        error(task_state.capture("Lune cannot simulate camera-relative Humanoid.Move. Use world space or test in Studio Play."), 0)
    end
    local magnitude: number = direction.Magnitude
    moveInputs[raw] = if magnitude == 0 then nil elseif magnitude > 1 then direction.Unit else direction
    return true
end
