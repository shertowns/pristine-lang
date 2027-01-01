local function luneRobloxHost(): any return (require :: any)('@lune/roblox') end
local function testInstanceNew(className: string): any
    local rbx = luneRobloxHost()
    if rbx == nil then error('requires linked Roblox runtime', 0) end
    local instance = rbx.Instance.new(className)
    if instance:IsA("BasePart") then
        -- Lune 0.11.2 has no defaults for these assembly properties.
        instance.AssemblyLinearVelocity = rbx.Vector3.zero
        instance.AssemblyAngularVelocity = rbx.Vector3.zero
    end
    return instance
end
local function testWorkspace(): any
    local rbx = luneRobloxHost()
    return if rbx ~= nil then rbx.Instance.new("Workspace") else nil
end
