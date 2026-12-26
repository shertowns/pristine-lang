local fs,luau,process,rbx = require("@lune/fs"), require("@lune/luau"), require("@lune/process"), require("@lune/roblox")
local tree = rbx.deserializePlace(fs.readFile(process.args[1]))
local queue,cache,reports = {}, {}, {}
local shutdown
local function wrap(inst)
    return {
        instance = inst,
        GetService = function(_, name) return wrap(inst:GetService(name)) end,
        WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
        BindToClose = function(_, fn) shutdown=fn end,
    }
end
local function defer(fn)
    table.insert(queue, coroutine.create(fn))
end
local env = {game=wrap(tree),task={defer=defer},warn=function(x) table.insert(reports,x) end}
local function load(inst)
    local bytes=luau.compile(inst.Source,{optimizationLevel=tonumber(process.args[2])})
    return luau.load(bytes,{environment=env,injectGlobals=true,debugName=inst.Name})()
end
env.require = function(proxy)
    local inst = proxy.instance
    if not cache[inst] then cache[inst] = load(inst) end
    return cache[inst]
end
load(tree.ServerScriptService.Boot)
local api = assert(cache[tree.ServerScriptService.App])
local status = api.result()
api.register(api["$realm"].app, status)
defer(shutdown)
for _=1,100 do
    if #queue==0 then break end
    local ok,err = coroutine.resume(table.remove(queue,1))
    assert(ok,tostring(err))
end
assert(#queue == 0 and #reports == 0, table.concat(reports,"\n"))
assert(api.read(status)==17)
assert(api.none_ok() and api.vec_ok())
local ok, issue = pcall(api.boundary, "invalid")
assert(not ok and string.find(tostring(issue), "E0301", 1, true))
print("passed")
