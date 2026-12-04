local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local place = rbx.deserializePlace(fs.readFile("place.rbxlx"))
local env = {
    game = {BindToClose = function() end},
    task = require("@lune/task"),
    warn = error,
}
local entry = luau.load(place.ServerStorage.Observations.Source, {
    environment = env, injectGlobals = true,
})()

local calls, accepted = 0, 0
local data = {hp = 12.5, floor = 0, status = {grounded = false, label = "air"}}
local result = data
local api = entry["$bindHost"]({Sensor = {
    observe = function()
        calls += 1
        return result
    end,
    accepted = function() accepted += 1 end,
}})

local first = api.capture()
assert(calls == 1 and accepted == 1)
data.hp, data.floor = 0, 3
data.status.grounded, data.status.label = true, "stone"
local second = api.capture()
assert(calls == 2 and accepted == 2)
assert(api.hp(first) == 12.5 and api.floor_number(first) == 0)
assert(api.grounded(first) == false and api.label(first) == "air")
assert(api.hp(second) == 0 and api.floor_number(second) == 3)
assert(api.grounded(second) == true and api.label(second) == "stone")
assert(not pcall(api.hp, data), "raw host table passed the nominal boundary")

for _, bad in {
    false,
    {floor = 0, status = data.status},
    {hp = "0", floor = 0, status = data.status},
    {hp = 0/0, floor = 0, status = data.status},
    {hp = math.huge, floor = 0, status = data.status},
    {hp = 0, floor = 0.5, status = data.status},
    {hp = 0, floor = 0, status = {label = "air"}},
} do
    result = bad
    local before = calls
    assert(not pcall(api.capture), "accepted malformed observation")
    assert(calls == before + 1 and accepted == 2, "invalid observation reached the caller")
end
