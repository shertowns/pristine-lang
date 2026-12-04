--!strict
local first = game:GetService("ReplicatedFirst")
local Charm = require(first:WaitForChild("Charm"))
local root = first:WaitForChild("App")
local events: {string} = {}
Charm.counter = Charm.atom(40)
Charm.observe = function(instance: any, label: string)
    assert(rawequal(instance, Charm), "adapter received another library")
    table.insert(events, label)
end

local entry = require(root)
for key in entry do assert(key == "$bindHost", "export visible before binding") end
assert(entry.advance == nil and entry["$nativeHost"] == nil)
local bind = entry["$bindHost"]
assert(type(bind) == "function")
local accessorCalls = 0
local inherited = setmetatable({}, {__index = function()
    accessorCalls += 1
    return Charm
end})
local invalidMaps: {any} = {false, {}, {Charm = true}, {Charm = Charm, Other = Charm}, inherited}
for _, bad in invalidMaps do
    assert(not pcall(bind, bad), "invalid host map accepted")
end
assert(accessorCalls == 0 and #events == 0 and Charm.counter() == 40)

local inputs = {Charm = Charm}
local api = require(root)["$bindHost"](inputs)
assert(table.concat(events, ",") == "dependency,root,start" and Charm.counter() == 43)
local replacement = {counter = Charm.atom(0), observe = function() end}
inputs.Charm = replacement
assert(not pcall(bind, {Charm = Charm}), "same instance rebound")
assert(not pcall(bind, inputs), "replacement accepted")
assert(replacement.counter() == 0)
assert(api.advance() == 44 and Charm.counter() == 44)
assert(table.concat(events, ",") == "dependency,root,start,advance")
