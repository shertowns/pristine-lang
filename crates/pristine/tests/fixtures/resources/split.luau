local rbx = require("@lune/roblox")
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local model = rbx.deserializePlace(fs.readFile("resource.rbxlx"))
local service = model:GetService("ServerScriptService")
local root, dependency = service.Owner.Source, service.Closer.Source
assert(string.find(dependency, "function functions.f_0_settle", 1, true))
assert(not string.find(root, "function functions.f_0_settle", 1, true))
for level = 0, 2 do
    local game = {}
    function game:GetService(name)
        assert(name == "ServerScriptService")
        return {WaitForChild = function(_, child) return service[child] end}
    end
    function game:BindToClose(_) end
    local env = {game = game, task = require("@lune/task")}
    local function loadModule(source)
        return luau.load(luau.compile(source, {optimizationLevel = level}), {environment = env, injectGlobals = true})()
    end
    env.require = function(inst)
        assert(inst == service.Closer)
        return loadModule(inst.Source)
    end
    local exports = loadModule(root)
    exports.empty_join()
    exports.sync()
    local ok, panic = pcall(exports.witness)
    assert(not ok and type(panic) == "table" and string.find(panic.cause, "R0002: assertion failed", 1, true))
    assert(#panic.attached == 0)
end
