local rbx = require("@lune/roblox")
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local level = tonumber(require("@lune/process").args[1])
local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
local queue, timers, bindings, signals = {}, {}, {}, {}
local renders, unbound, disconnected = {}, 0, 0
local run = {Heartbeat={Connect=function(_,invoke)
    signals[invoke] = true
    return {Disconnect=function() assert(signals[invoke]); signals[invoke]=nil; disconnected+=1 end}
end}}
function run:BindToRenderStep(key,priority,invoke)
    assert(not bindings[key])
    bindings[key]={priority,invoke}
    table.insert(renders,invoke)
end
function run:UnbindFromRenderStep(key) assert(bindings[key]); bindings[key]=nil; unbound+=1 end
local hull = {ClassName="Model",Name="boat",frame=rbx.CFrame.identity}
function hull:GetPivot() return self.frame end
function hull:PivotTo(frame) assert(typeof(frame)=="CFrame"); self.frame=frame end
local function folder(name, children)
    return {
        ClassName="Folder",Name=name,children=children,
        GetChildren=function(self) return self.children end,
        FindFirstChild=function(self, n)
            for _, c in self.children do if c.Name == n then return c end end
            return nil
        end,
    }
end
local hangar=folder("hangar",{hull})
local session=folder("session",{hangar})
local objects={[hull]=true,[hangar]=true,[session]=true}
local blocking=false
local workspace = {}
function workspace:Blockcast(frame,size,direction,params)
    assert(frame==hull.frame and size==rbx.Vector3.new(2,2,2) and direction==rbx.Vector3.xAxis)
    assert(params.FilterType=="Exclude" and #params.FilterDescendantsInstances==1 and params.FilterDescendantsInstances[1]==hull)
    return if blocking then {Distance=.75,Position=rbx.Vector3.new(1.75,0,0),Normal=-rbx.Vector3.xAxis} else nil
end
local function wrap(inst)
    return {instance=inst,
        GetService=function(_,n) return if n=="Workspace" then workspace elseif n=="RunService" then run else wrap(inst:GetService(n)) end,
        WaitForChild=function(_,n) return wrap(assert(inst:FindFirstChild(n))) end}
end
local env = {
    game=wrap(tree),task={defer=function(f) table.insert(queue,f) end,delay=function(_,f) table.insert(timers,f);return f end},
    Color3=rbx.Color3,CFrame=rbx.CFrame,Vector3=rbx.Vector3,Enum={RaycastFilterType={Exclude="Exclude"}},RaycastParams={new=function() return {} end},
    typeof=function(v) return if objects[v] then "Instance" else typeof(v) end,
}
local api
local function load(inst)
    return luau.load(luau.compile(inst.Source,{optimizationLevel=level}),{environment=env,injectGlobals=true,debugName=inst.Name})()
end
env.require=function(target) api=load(target.instance);return api end
load(tree.ReplicatedFirst.Boot)
assert(api["$toColor3"](api.tint(17, 128, 254)) == rbx.Color3.fromRGB(17, 128, 254))
assert(api.maths()==4 and api.coords())
local h=assert(api["$engineHandle"](hull))
local saved = hull.frame
for _,z in {2,-1} do
    hull.frame = {GetComponents = function() return 0,0,0,1,0,0,0,1,0,0,0,z end}
    assert(not pcall(api.baseX,h))
end
hull.frame = saved
assert(not pcall(api.originX,table.freeze({0,0,0,1,0,0,0,1,0,0,0,1})))
api.rotateHull(h)
local expected = rbx.CFrame.new(3,4,5)*rbx.CFrame.Angles(.4,-.6,.2)*rbx.CFrame.new(-1,2,-3)*rbx.CFrame.Angles(-.25,.5,-.75)
local values, wanted = {hull.frame:GetComponents()}, {expected:GetComponents()}
for i,v in wanted do assert(math.abs(values[i]-v)<1e-5, "world pose component " .. i) end
hull.frame = saved
local s=assert(api["$engineHandle"](session))
assert(not pcall(api.tooFar,h))
for _,pair in {{0,1},{512.0000001,1},{1,1024.000001},{1e-100,1}} do
    assert(not pcall(api.query,h,pair[1],pair[2]))
end
assert(api.vehicle(s)==h)
hangar.children={folder("boat",{})}
assert(api.vehicle(s)==nil)
local replacement={ClassName="Model",Name="boat"}
objects[replacement]=true
hangar.children={replacement}
assert(api.vehicle(s)==api["$engineHandle"](replacement) and api.vehicle(s)~=h)
assert(api.drive(h)==0 and api.baseX(h)==1)
blocking=true
assert(api.drive(h)==0.75 and api.baseX(h)==1)
local result
local worker=coroutine.create(function() result=api.frames(h) end)
assert(coroutine.resume(worker))
local function tick()
    assert(#timers==1)
    table.remove(timers,1)()
    while #queue>0 do table.remove(queue,1)() end
end
local ordered={}
for _,binding in bindings do table.insert(ordered,binding) end
assert(#ordered==2)
table.sort(ordered,function(a,b) return a[1]<b[1] end)
assert(ordered[1][1]==199 and ordered[2][1]==201)
for _,binding in ordered do binding[2](.125) end
tick()
for callback in signals do callback(.125) end
tick()
assert(unbound==2 and disconnected==1 and next(bindings)==nil and next(signals)==nil)
-- Even callbacks already queued by the engine see the disconnected flag.
for _,queued in renders do queued(.125) end
tick()
assert(coroutine.status(worker)=="dead" and result==132)
local fromV, toV = api["$fromVector3"], api["$toVector3"]
local fromP, toP = api["$fromCFrame"], api["$toCFrame"]
assert(toV(fromV(rbx.Vector3.yAxis)) == rbx.Vector3.yAxis)
assert(api.originX(fromP(expected)) == expected.X and toP(fromP(expected)) == expected)
local precise = 1 + 2^-40
assert(api.originX(api.makeFrame(precise)) == precise)
assert(toP(api.makeFrame(precise)).X == 1 and toV(api.makeVector(precise)).X == 1)
assert(toP(api.makeFrame(1e100)) == nil and toV(api.makeVector(-1e100)) == nil)

local excluded = rbx.Instance.new("Model")
local queries = 0
local function checkFilter(params)
    queries += 1
    assert(params.FilterType == "Exclude" and #params.FilterDescendantsInstances == 1)
    assert(params.FilterDescendantsInstances[1] == excluded)
end
function workspace:Raycast(_origin, _dir, params) checkFilter(params) end
function workspace:Blockcast(_frame, _size, _dir, params) checkFilter(params) end
assert(api.nativeRay(excluded) and api.nativeBlock(excluded))
assert(not pcall(api.drive, excluded))
local ok, err = pcall(api.nativeRay, rbx.Instance.new("Workspace"))
assert(not ok and string.find(tostring(err), "invalid Roblox.Model exclusion", 1, true))
-- A cast must not prevent native destruction or admit the stale instance afterwards.
ok, err = pcall(api.destroyedRay, excluded)
assert(not ok and string.find(tostring(err), "invalid Roblox.Model exclusion", 1, true))
assert(queries == 2)
