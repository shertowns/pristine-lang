local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("client.rbxlx"))
local received
local function wrap(inst)
    return {
        instance = inst,
        GetService = function(_, name) return wrap(inst:GetService(name)) end,
        WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name), name)) end,
        FindFirstChild = function(_, name) return wrap(assert(inst:FindFirstChild(name), name)) end,
        IsA = function(_, class) return inst:IsA(class) end,
        FireServer = function(_, bytes)
            assert(inst == tree.ReplicatedStorage.Remotes.BuyItem)
            assert(received == nil, "unexpected second send")
            received = bytes
        end,
    }
end
local env = {game=wrap(tree), task=require("@lune/task")}
local cache = {}
env.require = function(target)
    local inst = target.instance
    if not cache[inst] then
        cache[inst] = luau.load(inst.Source, {environment=env, injectGlobals=true})()
    end
    return cache[inst]
end
luau.load(tree.ReplicatedFirst["Loading UI"].Boot.Source, {environment=env, injectGlobals=true})()
assert(received and buffer.len(received) == 12)
assert(buffer.readu32(received, 0) == 7 and buffer.readf64(received, 4) == -1)
