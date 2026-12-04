local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local fs = require("@lune/fs")
local api = luau.load(fs.readFile("api.luau"), {
    environment = {Vector3 = rbx.Vector3, CFrame = rbx.CFrame},
    injectGlobals = true,
})()
local fromV, toV = api["$fromVector3"], api["$toVector3"]
local fromP, toP = api["$fromCFrame"], api["$toCFrame"]
local v = rbx.Vector3.new(0.1, -3, 5)
local p = rbx.CFrame.new(v) * rbx.CFrame.Angles(.3, -.7, .1)
local vector, pose = assert(fromV(v)), assert(fromP(p))
assert(toV(api.callback().invoke(vector)) == v)
assert(toP(api.poses({pose})[1]) == p)
assert(not pcall(api.callback().invoke, v))
assert(not pcall(api.poses, {p}))
assert(not pcall(api.callback().invoke, pose))
local malformed = setmetatable({}, {__index = function() error("indexed malformed input") end})
for _, bad in {false, 0/0, malformed, table.freeze({1, 2, 3}), newproxy(true)} do
    assert(fromV(bad) == nil and fromP(bad) == nil)
    assert(toV(bad) == nil and toP(bad) == nil)
end
assert(fromV(nil) == nil and fromP(nil) == nil and toV(nil) == nil and toP(nil) == nil)
assert(fromV(p) == nil and fromP(v) == nil and toV(pose) == nil and toP(vector) == nil)
assert(toV(v) == nil and toP(p) == nil and fromV(vector) == nil and fromP(pose) == nil)
assert(fromV(rbx.Vector3.new(0/0, 0, 0)) == nil)
assert(fromP(rbx.CFrame.new(0, math.huge, 0)) == nil)
assert(fromP(rbx.CFrame.new(0,0,0, 1,0,0, 0,1,0, 0,0,-1)) == nil)
local isolated = require("./api")
assert(isolated["$fromVector3"](v) and isolated["$fromCFrame"](p))
assert(isolated["$toVector3"](vector) == nil and isolated["$toCFrame"](pose) == nil)
