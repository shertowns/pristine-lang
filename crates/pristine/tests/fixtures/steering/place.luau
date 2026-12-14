local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local process = require("@lune/process")
local tree = rbx.deserializePlace(fs.readFile(process.args[1]))
local level = tonumber(process.args[2])
local function signal()
    local callbacks = {}
    return {
        Connect = function(_, callback)
            callbacks[callback] = true
            return {Disconnect = function() callbacks[callback] = nil end}
        end,
        fire = function(...)
            for callback in callbacks do callback(...) end
        end,
    }
end

local world = {}
local objects = {}
local function player(id, x)
    local model = {ClassName = "Model", Name = "Vehicle", frame = rbx.CFrame.new(x, 0, 0)}
    function model:GetPivot() return self.frame end
    function model:PivotTo(frame) self.frame = frame end
    function model:IsDescendantOf(root) return root == world end
    local session = {ClassName = "Folder", Name = "DiveSession", size = {4, 2, 6}}
    function session:FindFirstChild(name) return if name == "Vehicle" then model else nil end
    function session:GetAttribute(name)
        if not self.size then return nil end
        if name == "HullX" then return self.size[1]
        elseif name == "HullY" then return self.size[2]
        elseif name == "HullZ" then return self.size[3]
        end
        return nil
    end
    local avatar = {ClassName = "Model", FindFirstChild = function(_, name) return if name == "DiveSession" then session else nil end}
    local p = {ClassName = "Player", UserId = id, Character = avatar}
    for _, instance in {model, session, avatar, p} do objects[instance] = true end
    return p, model, session
end

local alice, aHull, aSession = player(17, 0)
local bob, bHull = player(23, 100)
local inbound = signal()
local outgoing = {[alice]=signal(), [bob]=signal()}
local casts = {}
function world:Blockcast(frame, size, dir, params)
    local model = params.FilterDescendantsInstances[1]
    assert(model == aHull or model == bHull)
    assert(size == rbx.Vector3.new(4, 2, 6) and params.FilterType == "Exclude")
    table.insert(casts, {model, frame.Position.X, dir.X})
    if frame.Position.X <= 5 and frame.Position.X + dir.X > 5 then
        return {Distance = 5-frame.Position.X, Position = rbx.Vector3.new(5,0,0), Normal = -rbx.Vector3.xAxis}
    end
    return nil
end
local shutdown
local function boot(localPlayer)
    local cache = {}
    local function wrap(instance)
        local proxy = {instance = instance}
        function proxy:WaitForChild(name) return wrap(assert(instance:FindFirstChild(name))) end
        function proxy:FindFirstChild(name)
            local child = instance:FindFirstChild(name)
            return if child then wrap(child) else nil
        end
        function proxy:IsA(class) return instance:IsA(class) end
        function proxy:GetService(name)
            return if name == "Workspace" then world else wrap(tree:GetService(name))
        end
        function proxy:BindToClose(f) assert(not localPlayer and not shutdown); shutdown = f end
        if instance:IsA("RemoteEvent") then
            if instance.Name == "Trail" then
                proxy.OnServerEvent = inbound
                function proxy:FireServer(data)
                    assert(localPlayer and typeof(data) == "buffer")
                    inbound.fire(localPlayer, data)
                end
            else
                proxy.OnClientEvent = outgoing[localPlayer]
                function proxy:FireClient(recipient, data)
                    assert(not localPlayer and typeof(data) == "buffer")
                    outgoing[recipient].fire(data)
                end
            end
        end
        return proxy
    end
    local env = {
        game = wrap(tree), task = require("@lune/task"),
        CFrame = rbx.CFrame, Vector3 = rbx.Vector3, Enum = {RaycastFilterType={Exclude="Exclude"}},
        RaycastParams = {new=function() return {} end},
        typeof = function(v) return if objects[v] then "Instance" else typeof(v) end,
    }
    local function loadModule(inst)
        return luau.load(luau.compile(inst.Source, {optimizationLevel=level}), {
            environment=env, injectGlobals=true, debugName=inst.Name
        })()
    end
    env.require = function(proxy)
        local inst = proxy.instance
        if not cache[inst] then cache[inst] = loadModule(inst) end
        return cache[inst]
    end
    local folder = if localPlayer then tree.ReplicatedFirst else tree.ServerScriptService
    loadModule(folder.Boot)
    assert(cache[folder.Protocol], "the linked dependency was not loaded")
    return assert(cache[folder.Steering])
end

local server = boot(nil)
local a, b = boot(alice), boot(bob)
local stateA = a.track(a["$realm"].app)
local stateB = b.track(b["$realm"].app)
local function submit(api, rev, xs)
    local samples = {}
    for _, x in xs do table.insert(samples, api.sample(x, 0, 0)) end
    api.submit(rev, samples)
end

local actualSize = aSession.size
aSession.size = nil
submit(a, 20, {1})
assert(#casts == 0 and not a.current(stateA))
aSession.size = actualSize
submit(a, 21, {2, 6, 8})
local correction = a.current(stateA)
assert(correction.f_revision == 21 and correction.f_accepted == 1 and correction.f_x == 2)
assert(a.current(stateA) and not b.current(stateB))
assert(aHull.frame.Position.X == 2 and bHull.frame.Position.X == 100)
assert(#casts == 2 and casts[2][2] == 2 and casts[2][3] == 4)
submit(b, 7, {3, 5})
correction = b.current(stateB)
assert(correction.f_revision == 7 and correction.f_accepted == 2 and correction.f_x == 105)
assert(a.current(stateA).f_revision == 21 and #casts == 4)
inbound.fire(alice, buffer.create(1))
assert(#casts == 4 and a.current(stateA).f_revision == 21)
shutdown()
submit(a, 22, {1})
assert(#casts == 4 and a.current(stateA).f_revision == 21)
print("steering complete")
