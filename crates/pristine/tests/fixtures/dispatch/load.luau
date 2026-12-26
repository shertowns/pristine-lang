local args = require("@lune/process").args
local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("out.rbxlx"))
local function wrap(inst)
    return {
        instance = inst,
        GetService = function(_, name) return wrap(inst:GetService(name)) end,
        WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name), name)) end,
        BindToClose = function() end,
    }
end
local cache = {}
local env = {game = wrap(tree), task = require("@lune/task")}
local function execute(inst)
    return luau.load(luau.compile(inst.Source, {optimizationLevel = tonumber(args[2])}),
        {environment = env, injectGlobals = true})()
end
env.require = function(target)
    local inst = target.instance
    if not cache[inst] then cache[inst] = execute(inst) end
    return cache[inst]
end
local server = tree.ServerScriptService
execute(server.Bootstrap)
assert(cache[server[args[1]]].probe())
for _, module in server:GetChildren() do
    if module:IsA("ModuleScript") then
        assert(cache[module], module.Name .. " was never loaded")
    end
end
print("complete")
