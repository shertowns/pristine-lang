local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local source = require("@lune/fs").readFile("module.luau")
local api = luau.load(source, {
    environment = {Vector3 = rbx.Vector3, CFrame = rbx.CFrame, Color3 = rbx.Color3},
    injectGlobals = true,
})()

local function plain(value, keys)
    assert(type(value) == "table" and getmetatable(value) == nil and not table.isfrozen(value))
    for k in value do
        assert(table.find(keys, k), "unexpected key " .. tostring(k))
    end
    for _, k in keys do
        assert(rawget(value, k) ~= nil, "missing key " .. tostring(k))
    end
end

local function original(config)
    plain(config, {"engine", "backup", "catalog", "tubes", "slots", "enabled", "schedule", "automatic", "spare"})
    assert(config.automatic == false)
    plain(config.schedule, {1, 2, 3})
    for _, i in {1, 3} do
        local row = config.schedule[i]
        plain(row, {"kind", "coins"})
        assert(row.kind == "coins" and row.coins == 0)
    end
    local tokens = config.schedule[2]
    plain(tokens, {"kind", "tokens"})
    assert(tokens.kind == "tokens" and tokens.tokens == 3)
    for _, engine in {config.engine, config.backup, config.spare} do
        plain(engine, {"governor", "gears"})
        plain(engine.governor, {"maxRPM"})
        plain(engine.gears, {1, 2})
        assert(api.decodeEngine(engine))
        assert(engine.governor.maxRPM == 4000 and engine.gears[1] == 2 and engine.gears[2] == 4)
    end
    plain(config.catalog, {"standard"})
    plain(config.tubes, {1, 2})
    plain(config.slots, {-2})
    plain(config.enabled, {false})
    assert(config.slots[-2] == "port" and config.enabled[false] == false)
    for _, torpedo in {config.catalog.standard, config.tubes[1], config.tubes[2]} do
        plain(torpedo, {"speed", "offset", "mount", "tint"})
        assert(torpedo.speed == 80)
        assert(typeof(torpedo.offset) == "Vector3" and torpedo.offset == rbx.Vector3.new(1, 2, -3))
        assert(typeof(torpedo.mount) == "CFrame" and torpedo.mount == rbx.CFrame.new(1, 2, -3))
        assert(typeof(torpedo.tint) == "Color3" and torpedo.tint == rbx.Color3.fromRGB(24, 96, 255))
    end
end

local edited = api.newConfig()
local before = api.newConfig()
original(edited)
local first = edited.schedule[1]
first.kind = "tokens"
first.coins = nil
first.tokens = 9
plain(first, {"kind", "tokens"})
assert(first.tokens == 9 and edited.schedule[3].kind == "coins" and edited.schedule[3].coins == 0)
table.remove(edited.schedule, 2)
assert(#edited.schedule == 2)
edited.spare.gears[1] = 8
assert(edited.spare.gears[1] == 8 and edited.engine.gears[1] == 2)
edited.catalog.standard.speed = 120
assert(edited.catalog.standard.speed == 120 and edited.tubes[1].speed == 80)
edited.catalog.standard = nil
assert(next(edited.catalog) == nil)
edited.tubes[1].speed = 40
assert(edited.tubes[2].speed == 80)
edited.engine.governor.maxRPM = 6000
table.remove(edited.engine.gears, 1)
assert(edited.backup.governor.maxRPM == 4000 and edited.backup.gears[1] == 2)
edited.slots[-2] = "starboard"
edited.enabled[false] = true
original(before)
original(api.newConfig())
assert(table.isfrozen(api.STOCK) and api.STOCK.maxRPM == 4000)
assert(not pcall(function() api.STOCK.maxRPM = 0 end))
