local function testWorkspace(): any return game:GetService("Workspace") end
local function testInstanceNew(className: string): any
    local instance = Instance.new(className)
    if testWorld then testWorld.instances[instance] = true end
    return instance
end
