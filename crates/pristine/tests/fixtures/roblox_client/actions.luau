local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local rbx = require("@lune/roblox")
local listeners, fail, objects = 0, nil, {}
local function signal(name)
    local s={handlers={}}
    function s:Connect(invoke)
        if name == fail then error("injected listener failure") end
        self.handlers[invoke]=true
        listeners+=1
        return {Disconnect=function()
            assert(self.handlers[invoke])
            self.handlers[invoke]=nil
            listeners-=1
        end}
    end
    function s:fire(...)
        for f in table.clone(self.handlers) do f(...) end
    end
    return s
end

local game={}
local world, storage = {ClassName="Workspace"}, {}
local gui={ClassName="PlayerGui",Parent=game}
local button={ClassName="TextButton",Name="Salvage",Parent=gui,Destroying=signal("Destroying"),AncestryChanged=signal("AncestryChanged")}
function gui:GetChildren() return {button} end
function gui:IsA(class) return class=="PlayerGui" end
function gui:IsDescendantOf(root) return root==game end
function button:IsA(class) return class=="TextButton" or class=="GuiButton" or class=="GuiObject" end
function button:IsDescendantOf(root) return self.Parent~=nil and (root==game or root==gui) end
local player={ClassName="Player",FindFirstChildOfClass=function(_,class) assert(class=="PlayerGui"); return gui end}
local input={GetFocusedTextBox=function(self) return self.focus end}
for _, name in {"WindowFocusReleased","WindowFocused","TextBoxFocused","TextBoxFocusReleased","GamepadDisconnected"} do input[name]=signal(name) end
local services={Workspace=world, Players={LocalPlayer=player}, ReplicatedStorage=storage, UserInputService=input, RunService={IsClient=function() return true end}}
function game:GetService(name) return assert(services[name],name) end
local function new(class)
    local raw={ClassName=class}
    table.insert(objects,raw)
    for _, name in {"Destroying","AncestryChanged","StateChanged","Pressed","Released"} do raw[name]=signal(name) end
    function raw:Destroy()
        if self.destroyed then return end
        self.destroyed=true
        self.Destroying:fire()
        self.Parent=nil
        self.AncestryChanged:fire()
    end
    return raw
end
local function get(class,parent,name)
    local result={}
    for _, raw in objects do
        if not raw.destroyed and raw.ClassName==class and raw.Parent==parent and (not name or raw.Name==name) then table.insert(result,raw) end
    end
    return result
end
local function clean()
    assert(listeners==0,tostring(listeners))
    for _, raw in objects do assert(raw.destroyed,raw.ClassName) end
end

local env={
    _G={}, game=game, task=require("@lune/task"), Instance={new=new}, Enum=rbx.Enum,
    typeof=function(v) return if type(v)=="table" and v.ClassName then "Instance" else typeof(v) end,
}
local code=luau.compile(fs.readFile(process.args[1]),{optimizationLevel=tonumber(process.args[2])})
local m=luau.load(code,{environment=env,injectGlobals=true})()
local app=m["$realm"].app
fail="WindowFocused"
assert(not m.ready(m.watch(app)))
clean()
fail=nil
local state=m.watch(app)
assert(m.ready(state))
local dive=get("InputContext",storage,"dive")[1]
local swim=get("InputContext",storage,"swim")[1]
assert(dive.Enabled and dive.Priority==2000 and dive.Sink)
assert(swim.Enabled and swim.Priority==50 and not swim.Sink)
local a=get("InputAction",dive,"dive")[1]
local b=get("InputAction",swim,"swim")[1]
assert(a.Type==rbx.Enum.InputActionType.Bool and b.Type==rbx.Enum.InputActionType.Direction2D)
local keys=get("InputBinding",a)
local k=rbx.Enum.KeyCode
assert(#keys==3 and keys[1].KeyCode==k.E and keys[2].KeyCode==k.ButtonX and keys[3].UIButton==button)
local movement=get("InputBinding",b)
assert(#movement==2 and movement[2].KeyCode==k.Thumbstick1)
local axes=movement[1]
assert(axes.Up==k.W and axes.Down==k.S and axes.Left==k.A and axes.Right==k.D)
local oldPress=next(a.Pressed.handlers)
a.Pressed:fire()
a.Pressed:fire()
input.WindowFocusReleased:fire()
a.Pressed:fire()
assert(not dive.Enabled and not swim.Enabled and m.log(state)=="[1,2]")
input.WindowFocused:fire()
assert(dive.Enabled and swim.Enabled)
input.focus={}
a.Pressed:fire()
input.TextBoxFocused:fire(input.focus)
assert(not dive.Enabled and m.log(state)=="[1,2]")
input.focus=nil
input.TextBoxFocusReleased:fire()
assert(dive.Enabled)
a.Pressed:fire()
a.Released:fire()
b.StateChanged:fire("wrong shape")
b.StateChanged:fire(rbx.Vector2.new(0,0.1))
b.StateChanged:fire(rbx.Vector2.new(0,0.75))
input.GamepadDisconnected:fire()
assert(m.log(state)=="[1,2,1,2,3,4]",m.log(state))
a.Pressed:fire()
button.Parent=nil
button.AncestryChanged:fire()
assert(dive.destroyed and not swim.destroyed)
assert(m.tracking(state) == 2)
oldPress()
assert(m.log(state)=="[1,2,1,2,3,4,1,2]")
b.StateChanged:fire(rbx.Vector2.new(0,1))
swim:Destroy()
assert(m.tracking(state) == 0)
m.stop(state)
assert(m.log(state)=="[1,2,1,2,3,4,1,2,3,4]")
clean()
button.Parent=gui
local nextState=m.watch(app)
assert(m.ready(nextState))
oldPress()
assert(m.log(nextState)=="[]")
get("InputAction",get("InputContext",storage,"dive")[1])[1].Pressed:fire()
m.stop(nextState)
m.stop(nextState)
assert(m.log(nextState)=="[1,2]")
clean()
local idle = m.watch(app)
assert(m.tracking(idle) == 3)
button.Parent=nil
button.AncestryChanged:fire()
assert(m.tracking(idle) == 2 and m.log(idle) == "[]")
m.stop(idle)
clean()
button.Parent=gui
local fallback=m.fallback(app)
local original=get("InputAction",get("InputContext",storage,"salvage")[1])[1]
original.Pressed:fire()
button.Parent=nil
button.AncestryChanged:fire()
assert(original.destroyed and m.log(fallback)=="[1,2]")
local newAction=get("InputAction",get("InputContext",storage,"salvage")[1])[1]
assert(original~=newAction)
newAction.Pressed:fire()
assert(m.log(fallback)=="[1,2,3]")
get("InputBinding",newAction)[1]:Destroy()
assert(newAction.destroyed and m.log(fallback)=="[1,2,3,4]")
m.stop(fallback)
clean()
print("confirmed")
