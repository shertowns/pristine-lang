local rbx = require("@lune/roblox")
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local tree = rbx.deserializePlace(fs.readFile("camera.rbxlx"))
local queue, timers, frames = {}, {}, {}
local workspace = {}
local run = {}
function run:BindToRenderStep(key, priority, invoke)
    assert(priority == 201 and not frames[key]); frames[key] = invoke
end
function run:UnbindFromRenderStep(key) assert(frames[key]); frames[key] = nil end
local function wrap(inst)
    return {instance = inst,
        GetService = function(_, n)
            return if n == "Workspace" then workspace elseif n == "RunService" then run else wrap(inst:GetService(n))
        end,
        WaitForChild = function(_, n) return wrap(assert(inst:FindFirstChild(n))) end}
end
local env = {
    game=wrap(tree), CFrame=rbx.CFrame, Enum={CameraType={Scriptable="Scriptable"}},
    task={defer=function(f) table.insert(queue,f) end, delay=function(_,f) table.insert(timers,f); return f end},
}
local api
env.require=function(target)
    api=luau.load(luau.compile(target.instance.Source,{optimizationLevel=2}),{environment=env,injectGlobals=true})()
    return api
end
luau.load(tree.ReplicatedFirst.Boot.Source,{environment=env,injectGlobals=true})()
local function session(x)
    local result = {}
    local co = coroutine.create(function() result.count = api.diveCamera(x) end)
    assert(coroutine.resume(co))
    local timer = assert(table.remove(timers))
    return function()
        timer()
        while #queue > 0 do table.remove(queue,1)() end
        assert(coroutine.status(co) == "dead")
        return result.count
    end
end
local function tick()
    for _, callback in frames do callback(.25) end
end
local first = {CameraType="Custom", CFrame=rbx.CFrame.new(7,8,9), CameraSubject="avatar"}
local second = {CameraType="Track", CFrame=rbx.CFrame.new(17,18,19), CameraSubject="respawned"}
local before, replacement = first.CFrame, second.CFrame
workspace.CurrentCamera=first
local endA=session(10)
tick()
assert(first.CameraType=="Scriptable" and first.CFrame.X==10.25)
local endB=session(20)
tick()
assert(first.CFrame.X==20.25)
workspace.CurrentCamera=second
tick()
assert(first.CameraType=="Custom" and first.CFrame==before)
assert(second.CameraType=="Scriptable" and second.CFrame.X==20.25)
assert(endB()==7 and second.CFrame.X==10.25)
workspace.CurrentCamera=nil
tick()
assert(second.CameraType=="Track" and second.CFrame==replacement)
workspace.CurrentCamera=second
tick()
assert(second.CFrame.X==10.25)
assert(endA()==7 and second.CameraType=="Track" and second.CFrame==replacement)

-- Out-of-order disposal leaves the newest override in charge. A queued frame
-- after disconnect must not run the provider or touch a replacement camera.
local endC=session(30)
tick()
local endD=session(40)
local queued = {}
for _, cb in frames do table.insert(queued,cb) end
tick()
assert(endC()==7 and second.CFrame.X==40.25)
workspace.CurrentCamera=first
assert(endD()==7 and second.CFrame==replacement and first.CFrame==before)
for _, cb in queued do cb(.25) end
assert(next(frames)==nil and first.CameraSubject=="avatar" and second.CameraSubject=="respawned")
assert(first.CameraType=="Custom" and second.CameraType=="Track")
-- Roblox may have already destroyed the previous CurrentCamera before this frame.
local backing = {CameraType="Custom", CFrame=before, Parent=workspace}
local destroyed = false
local doomed = setmetatable({}, {__index=backing,__newindex=function(_,k,v)
    assert(not destroyed, "destroyed camera")
    backing[k] = v
end})
workspace.CurrentCamera=doomed
local endE=session(50)
tick()
assert(backing.CameraType=="Scriptable")
destroyed=true
backing.Parent=nil
workspace.CurrentCamera=second
tick()
assert(second.CFrame.X==50.25)
assert(endE()==7 and second.CameraType=="Track" and second.CFrame==replacement)
-- An immediate CameraType listener can also replace CurrentCamera during the write.
local during = {CameraType="Custom", CFrame=before, Parent=workspace}
local switching = true
local redirected = setmetatable({}, {__index=during,__newindex=function(_,k,v)
    during[k] = v
    if switching and k=="CameraType" then switching=false; workspace.CurrentCamera=second end
end})
workspace.CurrentCamera=redirected
local endF=session(60)
tick()
assert(during.CameraType=="Custom" and during.CFrame==before)
assert(second.CameraType=="Track" and second.CFrame==replacement)
tick()
assert(second.CFrame.X==60.25)
assert(endF()==7 and second.CameraType=="Track" and second.CFrame==replacement)
print("camera overrides restore both instances, including after replacement and out-of-order disposal")
