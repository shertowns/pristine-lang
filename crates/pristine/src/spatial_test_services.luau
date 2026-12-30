-- The deterministic world has an instance hierarchy but no colliders.
local function miss() return nil end
local function noParts() return {} end
local spatialWorkspace = {
    Raycast = miss,
    Blockcast = miss,
    GetPartBoundsInBox = noParts,
    GetPartBoundsInRadius = noParts,
}
local function spatialService(name: string): any
    if name == "Workspace" then return spatialWorkspace end
    error("requires linked Roblox service")
end
