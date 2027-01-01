local function onWedgeSide(hit: any, x: number, side: number): boolean
    if hit == nil then return false end
    local part = hit.Instance
    return (part.ClassName == "WedgePart" or (part.ClassName == "Part" and part.Shape == Enum.PartType.Wedge))
        and part.CFrame.Rotation == CFrame.identity
        and part.Position.X + side * part.Size.X / 2 == x
end

local function rEngineRaycast(origin: any, direction: any, params: any?): any
    local world = spatialService("Workspace")
    local hit = world:Raycast(origin, direction, params)
    if hit ~= nil or direction.X ~= 0 then return hit end

    -- r-engine 0.41 rejects rays lying in a wedge's side plane, even when
    -- two aligned wedges share it. Probe beyond float32 rounding, but
    -- require both exact edges at the original X so a real gap stays open.
    local offset = Vector3.new(math.max(1024, math.abs(origin.X)) * 2^-22, 0, 0)
    local right = world:Raycast(origin + offset, direction, params)
    if not onWedgeSide(right, origin.X, -1) then return nil end
    local left = world:Raycast(origin - offset, direction, params)
    if not onWedgeSide(left, origin.X, 1) or left.Instance == right.Instance
        or left.Distance ~= right.Distance or left.Normal ~= right.Normal then return nil end
    return {
        Instance = right.Instance, Distance = right.Distance, Normal = right.Normal,
        Position = Vector3.new(origin.X, right.Position.Y, right.Position.Z),
    }
end
