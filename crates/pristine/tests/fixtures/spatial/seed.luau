local rbx = require("@lune/roblox")
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("world.rbxlx"))
local queue = {1,2,1,0,1.5,2147483647}
local news=0
local rng = {new=function(...)
    assert(select("#",...) == 0, "engine must supply entropy")
    news+=1
    return {NextInteger=function(_,lo,hi)
        assert(lo == 1 and hi == 2147483646)
        return table.remove(queue,1)
    end}
end}
local function wrap(inst)
    return {instance=inst,
        GetService=function(_,n) return wrap(inst:GetService(n)) end,
        WaitForChild=function(_,n) return wrap(assert(inst:FindFirstChild(n))) end,
        BindToClose=function() end}
end
local env={game=wrap(tree),task={defer=function() end},warn=error,Random=rng}
local function load(inst)
    return luau.load(luau.compile(inst.Source,{optimizationLevel=2}),{environment=env,injectGlobals=true,debugName=inst.Name})()
end
local modules={}
env.require=function(target)
    local inst=target.instance
    if not modules[inst] then modules[inst]=load(inst) end
    return modules[inst]
end
load(tree.ServerScriptService.Boot)
assert(news==0,"loading must not consume entropy")
local api=modules[tree.ServerStorage.Islands]
for _,expected in {48271,96542,48271} do assert(api.draw()==expected) end
for _=1,3 do assert(not pcall(api.draw)) end
assert(news==6 and #queue==0)
