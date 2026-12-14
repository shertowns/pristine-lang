local roblox = require("@lune/roblox")
local world, casts = {}, {}
local aHull, aSession, bHull

local function vehicle(ctx, player, x)
    local model = ctx:instance({ClassName = "Model", Name = "Vehicle", frame = roblox.CFrame.new(x, 0, 0)})
    function model:GetPivot() return self.frame end
    function model:PivotTo(frame) self.frame = frame end
    function model:IsDescendantOf(root) return root == world end
    local session = ctx:instance({ClassName = "Folder", Name = "DiveSession", size = {4, 2, 6}})
    function session:FindFirstChild(name) return if name == "Vehicle" then model else nil end
    function session:GetAttribute(name)
        if not self.size then return nil end
        if name == "HullX" then return self.size[1]
        elseif name == "HullY" then return self.size[2]
        elseif name == "HullZ" then return self.size[3]
        end
        return nil
    end
    player.Character = ctx:instance({
        ClassName = "Model",
        FindFirstChild = function(_, name) return if name == "DiveSession" then session else nil end,
    })
    return model, session
end

function world:Blockcast(frame, size, dir, params)
    local model = params.FilterDescendantsInstances[1]
    assert(model == aHull or model == bHull)
    assert(size == roblox.Vector3.new(4, 2, 6) and params.FilterType == "Exclude")
    table.insert(casts, {model, frame.Position.X, dir.X})
    if frame.Position.X <= 5 and frame.Position.X + dir.X > 5 then
        return {Distance = 5-frame.Position.X, Position = roblox.Vector3.new(5,0,0), Normal = -roblox.Vector3.xAxis}
    end
    return nil
end

local function setup(ctx)
    ctx.services.Workspace = world
    ctx.globals.CFrame = roblox.CFrame
    ctx.globals.Vector3 = roblox.Vector3
    ctx.globals.Enum = {RaycastFilterType = {Exclude = "Exclude"}}
    ctx.globals.RaycastParams = {new = function() return {} end}
    aHull, aSession = vehicle(ctx, ctx.players[1], 0)
    bHull = vehicle(ctx, ctx.players[2], 100)
end

local function submit(api, rev, xs)
    local samples = {}
    for _, x in xs do table.insert(samples, api.sample(x, 0, 0)) end
    api.submit(rev, samples)
end

local function run(ctx)
    local a, b = ctx.clients[1], ctx.clients[2]
    local stateA = a.track(a["$realm"].app)
    local stateB = b.track(b["$realm"].app)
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
    ctx:send(1, "Trail", buffer.create(1))
    assert(#casts == 4 and a.current(stateA).f_revision == 21)
    ctx:shutdown()
    submit(a, 22, {1})
    assert(#casts == 4 and a.current(stateA).f_revision == 21)
    return {casts = #casts, firstRevision = a.current(stateA).f_revision, secondRevision = correction.f_revision}
end

return {name = "steering", players = {17, 23}, setup = setup, run = run}
