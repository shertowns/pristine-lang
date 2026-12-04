local fs = require("@lune/fs")
local luau = require("@lune/luau")
local roblox = require("@lune/roblox")
local task = require("@lune/task")

local function client()
    local tree = roblox.deserializePlace(fs.readFile("client.rbxlx"))
    local first = tree.ReplicatedFirst
    local game = {GetService = function(_, name)
        if name == "RunService" then return {IsStudio = function() return false end} end
        assert(name == "ReplicatedFirst", name)
        return {WaitForChild = function(_, child) return assert(first:FindFirstChild(child), child) end}
    end}
    local modules = {}
    local function run(script)
        local function requireModule(target)
            -- Charm 0.11.0 uses Roblox's @self alias for its private system module.
            if target == "@self/system" then target = assert(script:FindFirstChild("system")) end
            if not modules[target] then modules[target] = run(target) end
            return modules[target]
        end
        return luau.load(script.Source, {
            environment = {game = game, task = task, require = requireModule, script = script},
            injectGlobals = true, debugName = script.Name,
        })()
    end
    run(first.Boot)
    assert(modules[first.Adapter] == nil, "dependency loaded before game supplied the host")
    return first, run, modules
end

local first, run = client()
run(first.Game)

local fresh, _, modules = client()
local bind = modules[fresh.App]["$bindHost"]
local events = {}
local broken = {counter = function() return 0 end, observe = function(_, label)
    table.insert(events, label)
    if label == "start" then error("intentional startup failure") end
end}
local ok, err = pcall(bind, {Charm = broken})
assert(not ok and string.find(tostring(err), "intentional startup failure", 1, true))
assert(not pcall(bind, {Charm = broken}))
local replacement = {observe = function() error("rebound failed module") end}
assert(not pcall(bind, {Charm = replacement}))
assert(table.concat(events, ",") == "dependency,root,start,dispose", "startup must unwind the owned view once")
