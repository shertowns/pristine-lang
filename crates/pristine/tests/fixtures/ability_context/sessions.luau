local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local process = require("@lune/process")
local place = rbx.deserializePlace(fs.readFile(assert(process.args[1])))
local game = {BindToClose = function() end, GetService = function(_, name)
    return {WaitForChild = function(_, child) return place:GetService(name)[child] end}
end}
local modules = {}
local env = {game = game, task = require("@lune/task"), warn = error}
local function run(inst)
    return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
end
env.require = function(inst)
    if not modules[inst] then modules[inst] = run(inst) end
    return modules[inst]
end
run(place.ServerScriptService.Bootstrap)
local pending = {}
local api = modules[place.ServerStorage.Abilities]["$bindHost"]({AbilityContext = {
    take = function(ticket)
        local pair = pending[ticket]
        pending[ticket] = nil
        return pair
    end,
}})
local function open(ticket)
    local slot = api.new_slot()
    local owner = api.open_session(ticket, slot)
    return owner, api.current(slot)
end
local function rejects(marker, f, ...)
    local ok, err = pcall(f, ...)
    assert(not ok and string.find(tostring(err), marker, 1, true), tostring(err))
end
local a, b
local events = {}
local first = {
    grantMovement = function(distance, seconds)
        assert(distance == 12 and seconds == 0.5 and api.distance(a) == distance)
        assert(api.distance(b) == 0)
        table.insert(events, "A movement")
        api.enable_overdrive(a, 42)
    end,
    onOverdrive = function(endsAt)
        assert(endsAt == 42 and api.ends_at(a) == endsAt and api.ends_at(b) == 0)
        table.insert(events, "A overdrive")
    end,
}
pending.A = first
pending.B = {
    grantMovement = function(n, s)
        assert(n == 4 and s == 3)
        table.insert(events, "B movement")
    end,
    onOverdrive = function() error("unexpected B overdrive") end,
}
local ownerA, ownerB
ownerA, a = open("A")
ownerB, b = open("B")
local refused, absent = open("A")
assert(absent == nil)
api.close_session(refused)
first.grantMovement = function() error("replaced callback") end
rejects("invalid argument a", api.grant, first, 12, 0.5)
rejects("invalid argument seconds", api.grant, a, 12)
rejects("invalid argument endsAt", api.enable_overdrive, a)
for _, value in {"12", false, math.huge, -math.huge, 0/0} do
    rejects("invalid argument distance", api.grant, a, value, 0.5)
    rejects("invalid argument seconds", api.grant, a, 12, value)
    rejects("invalid argument endsAt", api.enable_overdrive, a, value)
end
assert(#events == 0 and api.distance(a) == 0)
assert(api.grant(a, 12, 0.5) == 42)
api.close_session(ownerA)
assert(api.grant(a, 99, 1) == nil and api.distance(a) == 12)
api.enable_overdrive(a, 88)
assert(api.ends_at(a) == 42)
assert(api.grant(b, 4, 3) == 0)
api.close_session(ownerB)
assert(table.concat(events, ",") == "A movement,A overdrive,B movement")

local owner, handle
pending.C = {grantMovement = function() api.close_session(owner) end, onOverdrive = function() end}
owner, handle = open("C")
assert(api.grant(handle, 1, 2) == nil)

local suspended
local pastYield = false
pending.D = {
    grantMovement = function()
        suspended = coroutine.running()
        coroutine.yield()
        pastYield = true
    end,
    onOverdrive = function() return true end,
}
owner, handle = open("D")
rejects("callback yielded", api.grant, handle, 1, 2)
assert(coroutine.status(suspended) == "dead" and not coroutine.resume(suspended) and not pastYield)
rejects("must return unit", api.enable_overdrive, handle, 3)
api.close_session(owner)
pending.E = {
    grantMovement = function() error("grant failed") end,
    onOverdrive = function() coroutine.yield() end,
}
owner, handle = open("E")
rejects("grant failed", api.grant, handle, 1, 2)
rejects("callback yielded", api.enable_overdrive, handle, 3)
api.close_session(owner)
