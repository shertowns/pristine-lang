local fs = require("@lune/fs")
local luau = require("@lune/luau")
local Instance = require("@lune/roblox").Instance

local function player()
    local p = Instance.new("Player")
    p.Name, p.UserId = "Diver", 42
    return p
end
local first, rejoin = player(), player()
local model, otherModel = Instance.new("Model"), Instance.new("Model")
for level = 0, 2 do
    local function loadModule(name)
        return luau.load(luau.compile(fs.readFile(name .. ".luau"), {optimizationLevel = level}))()
    end
    local api = loadModule("ledger")
    local wrap = api["$engineHandle"]
    local handle, nextHandle, target = assert(wrap(first)), assert(wrap(rejoin)), assert(wrap(model))
    local byHandle = {[handle] = first, [nextHandle] = rejoin}
    local hit = api.credit(handle, target)
    assert(api.matches(hit, api.credit(wrap(first), wrap(model))))
    assert(not api.matches(hit, api.credit(nextHandle, target)))
    assert(not api.matches(hit, api.credit(handle, assert(wrap(otherModel)))))
    assert(byHandle[api.recipient(hit)] == first)
    byHandle[handle] = nil
    assert(byHandle[api.recipient(hit)] == nil)
    assert(byHandle[api.recipient(api.credit(nextHandle, target))] == rejoin)
    assert(not pcall(api.credit, first, target) and not pcall(api.credit, handle, model))
    assert(not pcall(api.credit, target, target) and not pcall(api.credit, handle, handle))
    assert(not wrap({ClassName="Player"}) and not wrap(Instance.new("DataStoreService")))
    local separateWrap = loadModule("record_only")["$engineHandle"]
    local foreign = assert(separateWrap(first))
    assert(foreign == separateWrap(first) and not pcall(api.credit, foreign, target))
end
