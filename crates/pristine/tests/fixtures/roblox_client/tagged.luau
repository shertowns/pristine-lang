local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local function signal()
    local s={listeners={}}
    function s:Connect(invoke)
        self.listeners[invoke]=true
        return {Disconnect=function()
            assert(self.listeners[invoke])
            self.listeners[invoke]=nil
        end}
    end
    function s:fire(value)
        for f in table.clone(self.listeners) do f(value) end
    end
    return s
end

local game={}
local world={ClassName="Workspace", Parent=game}
local function part(parent)
    local raw={ClassName="Part", Parent=parent, Destroying=signal(), tagged=true}
    function raw:IsA(class) return class=="BasePart" or class=="Part" end
    function raw:IsDescendantOf(root)
        local at=self.Parent
        while at and at~=root do at=at.Parent end
        return at~=nil
    end
    return raw
end
local chest, hidden=part(world),part(nil)
local player={ClassName="Player",IsDescendantOf=function() return false end,FindFirstChildOfClass=function() return nil end}
local added,removed=signal(),signal()
local tags={}
function tags:GetInstanceAddedSignal(tag) assert(tag=="Salvage") return added end
function tags:GetInstanceRemovedSignal(tag) assert(tag=="Salvage") return removed end
function tags:GetTagged(tag) assert(tag=="Salvage") return {chest,player,hidden} end
function tags:HasTag(raw,tag) assert(raw==chest and tag=="Salvage") return raw.tagged end
local services={Workspace=world, Players={LocalPlayer=player}, CollectionService=tags, RunService={IsClient=function() return true end}}
function game:GetService(name) return assert(services[name],name) end
local env={
    _G={}, game=game, task=require("@lune/task"),
    typeof=function(v) return if type(v)=="table" and v.ClassName then "Instance" else typeof(v) end,
}
local code=luau.compile(fs.readFile(process.args[1]),{optimizationLevel=tonumber(process.args[2])})
local m=luau.load(code,{environment=env,injectGlobals=true})()
local state=m.watch(m["$realm"].app)
assert(m.log(state)=="[1]")
added:fire(chest)
removed:fire(hidden)
removed:fire(player)
removed:fire(chest) -- obsolete removal, still tagged and visible
assert(m.log(state)=="[1]")
chest.Parent=nil
removed:fire(chest)
assert(m.log(state)=="[1,2]" and not next(chest.Destroying.listeners))
added:fire(chest) -- stale addition while streamed out
assert(m.log(state)=="[1,2]")
chest.Parent=world
added:fire(chest)
chest.tagged=false
removed:fire(chest)
chest.tagged=true
added:fire(chest)
assert(m.log(state)=="[1,2,1,2,1]")
m.stop(state)
assert(m.log(state)=="[1,2,1,2,1,2]")
for _, s in {added,removed,chest.Destroying} do assert(not next(s.listeners)) end
local ok,fault=pcall(m.cleanup_failures,m["$realm"].app)
assert(not ok and type(fault)=="table" and #fault.attached==1,tostring(fault))
assert(string.find(fault.cause,"R0002") and #fault.traceback>0)
assert(string.find(fault.attached[1].cause,"R0002") and #fault.attached[1].traceback>0)
-- Stale service references must not authorize new work. A delayed removal
-- still identifies a handle the subscriber previously received.
local function subtree()
    local folder = part(world)
    folder.ClassName = "Folder"
    local target, avatar = part(folder),part(folder)
    avatar.ClassName = "Model"
    local human = part(avatar)
    human.ClassName = "Humanoid"
    function avatar:FindFirstChildOfClass(class)
        assert(not self.dead,"queried a destroyed character")
        assert(class=="Humanoid")
        return human
    end
    function folder:GetDescendants() return {avatar,human,target} end
    function folder:Destroy()
        for _,raw in {self,avatar,human,target} do
            raw.Parent=nil
            raw.dead=true
            function raw:IsDescendantOf(_) error("queried destroyed ancestry") end
        end
    end
    player.Character=avatar
    world.CurrentCamera=part(world)
    world.CurrentCamera.ClassName="Camera"
    world.CurrentCamera.CameraSubject=target
    return folder,target
end
local wrap=m["$engineHandle"]
local folder,target=subtree()
local cam=assert(wrap(world.CurrentCamera))
local avatar, human, subject=m.character(),m.humanoid(),m.subject(cam)
assert(avatar and human and subject and subject==wrap(target))
local count=m.teardown(m["$realm"].app,wrap(folder),subject)
assert(not m.character() and not m.humanoid() and not m.subject(cam))
assert(not wrap(folder) and not wrap(target))
removed:fire(target)
assert(m.removals(count)==1)
local second=subtree()
local assigned,reason=pcall(m.reset_subject,wrap(second),wrap(world.CurrentCamera))
assert(not assigned and string.find(tostring(reason),"detached or invalid client handle",1,true),tostring(reason))
print("confirmed")
