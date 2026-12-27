local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local rbx = require("@lune/roblox")

local listeners, deferred = 0, {}
local function signal()
    local s = { handlers = {} }
    function s:Connect(fn)
        listeners += 1
        self.handlers[fn] = true
        return {Disconnect = function()
            assert(self.handlers[fn], "double disconnect")
            self.handlers[fn] = nil
            listeners -= 1
        end}
    end
    function s:fire(...)
        for fn in table.clone(self.handlers) do fn(...) end
    end
    return s
end

-- Keep real property and enum checking. Add only the events used by the HUD.
local live, raw, parent = {}, {}, {}
local function new(class)
    local inst = rbx.Instance.new(class)
    local proxy = { Activated = signal() }
    if class == "ScreenGui" then
        proxy.resized = signal()
        proxy.AbsoluteSize = rbx.Vector2.new(720, 340)
        function proxy:GetPropertyChangedSignal(property)
            assert(property == "AbsoluteSize")
            return self.resized
        end
    end
    live[proxy], raw[proxy] = true, inst
    function proxy:Destroy()
        assert(live[self])
        live[self], parent[self] = nil, nil
        -- Roblox destroys implicit decorations with their owning frame.
        for child in live do
            if parent[child] == self then child:Destroy() end
        end
        inst:Destroy()
    end
    function proxy:IsA(name) return inst:IsA(name) end
    return setmetatable(proxy, {
        __index = function(_, k)
            if k == "Parent" then return parent[proxy] end
            return inst[k]
        end,
        __newindex = function(_, k, v)
            if k == "Parent" then
                parent[proxy] = v
                inst.Parent = raw[v] or v
            else
                inst[k] = v
            end
        end,
    })
end
local function find(name)
    local match
    for node in live do
        if node.Name == name then
            assert(not match, "duplicate " .. name)
            match = node
        end
    end
    return match
end

local tweens = {}
local service = {}
function service:Create(node, duration, goal)
    assert(node:IsA("CanvasGroup") and duration == 0.2)
    local t = {Completed = signal(), target = goal.GroupTransparency}
    function t:Play()
        assert(not tweens[node])
        tweens[node] = self
    end
    function t:finish()
        node.GroupTransparency = self.target
        self.Completed:fire()
        assert(not tweens[node])
    end
    function t:Cancel()
        self.cancelled = true
        self.Completed:fire()
    end
    function t:Destroy()
        assert(tweens[node] == self)
        tweens[node] = nil
    end
    return t
end

local changed = signal()
local players = {GetPropertyChangedSignal=function(_,name)
    assert(name == "LocalPlayer")
    return changed
end}
local function switch()
    local player = {ChildAdded=signal(),ChildRemoved=signal(),DescendantRemoving=signal()}
    function player:FindFirstChildOfClass(class)
        assert(class == "PlayerGui")
        return self.gui
    end
    players.LocalPlayer = player
    changed:fire()
    return player
end
local function flush()
    while #deferred > 0 do table.remove(deferred,1)() end
end
local services = {Players=players, TweenService=service, RunService={IsClient=function() return true end}}
local env = {
    game = {GetService=function(_,name) return assert(services[name],name) end},
    task = {defer=function(fn) table.insert(deferred,fn) end},
    Instance = {new=new}, Color3=rbx.Color3, Vector2=rbx.Vector2, UDim=rbx.UDim, UDim2=rbx.UDim2,
    Font=rbx.Font, Enum=rbx.Enum, TweenInfo={new=function(time,style,direction)
        assert(style == rbx.Enum.EasingStyle.Quad and direction == rbx.Enum.EasingDirection.Out)
        return time
    end},
}
local code = luau.compile(fs.readFile(process.args[1]),{optimizationLevel=tonumber(process.args[2])})
local m = luau.load(code,{environment=env,injectGlobals=true})()
local app = m["$realm"].app
local hud = m.show(app)
assert(not m.ready(hud) and not next(live) and not m.duplicate(hud))
local first = switch()
flush()
assert(not m.ready(hud))
first.gui = rbx.Instance.new("PlayerGui")
first.ChildAdded:fire(first.gui)
flush()
local screen = assert(find("Cargo"))
assert(m.ready(hud) and screen.Parent == first.gui and screen.DisplayOrder == 23 and screen.ResetOnSpawn)
assert(screen.ZIndexBehavior == rbx.Enum.ZIndexBehavior.Sibling)
local pearl = assert(find("Pearl"))
local aspect = assert(find("UIAspectRatioConstraint"))
local maximum = assert(find("UISizeConstraint"))
local limits = assert(find("UITextSizeConstraint"))
assert(aspect.Parent == find("Square") and aspect.AspectType == rbx.Enum.AspectType.FitWithinMaxSize and aspect.AspectRatio == 1)
assert(maximum.Parent == find("Panel") and maximum.MaxSize == rbx.Vector2.new(400,350))
assert(limits.Parent == find("Heading") and limits.MinTextSize == 22 and limits.MaxTextSize == 24)
local group = pearl.Parent
assert(group.GroupTransparency == 1 and tweens[group].target == 0)
assert(math.abs(find("Fill").Size.X.Scale-0.6) < 1e-6)
tweens[group]:finish()
tweens[find("Coral").Parent]:finish()
local oldClick = assert(next(pearl.Activated.handlers))
pearl.Activated:fire()
assert(m.count(hud) == 1 and find("Counter").Text == "Coins  1")
assert(find("UITextSizeConstraint") == limits and limits.MinTextSize == 10 and limits.MaxTextSize == 12)
assert(find("UIAspectRatioConstraint") == aspect and find("UISizeConstraint") == maximum)
assert(next(pearl.Activated.handlers) == oldClick and not next(tweens))

-- Roblox clamps both ends of a UITextSizeConstraint to 1..100.
m.set_rows(hud,{"TooLarge"})
assert(not m.ready(hud) and limits.MaxTextSize == 12 and find("Pearl") == pearl)
assert(not find("TooLarge") and not next(tweens))
m.set_rows(hud,{"Pearl","Coral"})
assert(m.ready(hud))

-- A failed renderer must suspend the current frame just like an invalid tree.
assert(not pcall(m.set_rows,hud,{"BadFrame"}))
assert(not m.ready(hud) and live[pearl])
oldClick()
assert(m.count(hud) == 1)
m.set_rows(hud,{"Pearl","Coral"})
assert(m.ready(hud))
local before = listeners
for _ = 1,3 do assert(not pcall(m.broken,hud)) end
assert(m.ready(hud) and before == listeners and not find("Other"))

-- Reject invalid frames before creating, changing or retiring any row.
m.set_rows(hud,{"Coral","Coral"})
assert(not m.ready(hud) and find("Pearl") == pearl and not next(tweens))
oldClick()
assert(m.count(hud) == 1)
m.set_rows(hud,{"Coral"})
assert(m.ready(hud) and not next(pearl.Activated.handlers))
local exit = assert(tweens[group])
local oldFinish = assert(next(exit.Completed.handlers))
group.GroupTransparency = 0.5
m.set_rows(hud,{"Coral","Pearl"})
assert(find("Pearl") == pearl and group.LayoutOrder == 2 and exit.cancelled)
assert(group.GroupTransparency == 0.5 and tweens[group].target == 0)
oldClick()
oldFinish()
assert(m.count(hud) == 1 and live[group])
tweens[group]:finish()
pearl.Activated:fire()
assert(m.count(hud) == 2)
assert(not live[aspect] and not live[limits] and not live[maximum])
m.set_rows(hud,{"Coral"})
tweens[group]:finish()
assert(not live[pearl] and not live[group])
local coral = assert(find("Coral"))

-- Engine removes a ResetOnSpawn screen. The replacement uses the latest atom.
first.DescendantRemoving:fire(screen)
screen.Parent = nil
assert(not m.ready(hud))
coral.Activated:fire()
assert(m.count(hud) == 2)
flush()
assert(m.ready(hud) and not live[screen] and not live[coral] and find("Counter").Text == "Coins  2")
local second = switch()
second.gui = rbx.Instance.new("PlayerGui")
flush()
assert(find("Cargo").Parent == second.gui and not next(first.ChildAdded.handlers))
local gui = second.gui
second.gui = nil
second.ChildRemoved:fire(gui)
find("Cargo").Parent = nil
flush()
assert(not next(live) and not m.ready(hud))
second.gui = gui
second.ChildAdded:fire(gui)
flush()
assert(m.ready(hud) and find("Coral") and not find("Pearl"))

-- A pending refresh and a queued click must not resurrect the closed HUD.
local queued = assert(next(find("Coral").Activated.handlers))
second.DescendantRemoving:fire(find("Cargo"))
m.hide(hud)
queued()
flush()
assert(not m.ready(hud) and m.count(hud) == 2 and not next(live) and not next(tweens) and listeners == 0)
local again = m.show(app)
assert(m.ready(again))
m.toolbar(again)
assert(find("Cargo").DisplayOrder == 23)
find("Raise").Activated:fire()
assert(find("Cargo").DisplayOrder == 31)
find("Lower").Activated:fire()
assert(find("Cargo").DisplayOrder == 19)
m.slots(again)
assert(find("Item").Text == "Item Fin" and find("Vacancy").Text == "Empty")
assert(not pcall(m.set_rows,again,{"BadFrame"}))
second.DescendantRemoving:fire(find("Cargo"))
find("Cargo").Parent = nil
assert(not pcall(flush))
assert(not find("Cargo") and not find("Vacancy") and find("Controls") and not next(tweens) and not m.ready(again))
m.set_rows(again,{"Reef"})
assert(m.ready(again) and find("Reef"))
m.hide(again)
assert(not next(live) and not next(tweens) and listeners == 0)
local responsive = m.adaptive(app)
local layer = assert(find("Ocean"))
local root = assert(find("wide"))
assert(root.Text == "1060" and m.ready(responsive))
assert(layer.ScreenInsets == rbx.Enum.ScreenInsets.None and not layer.ClipToDeviceSafeArea)
m.safe(responsive)
assert(layer.ScreenInsets == rbx.Enum.ScreenInsets.CoreUISafeInsets and layer.ClipToDeviceSafeArea)
local stale = assert(next(layer.resized.handlers))
layer.AbsoluteSize = rbx.Vector2.new(401.25, 713.75)
layer.resized:fire()
layer.resized:fire()
assert(#deferred == 1 and root.Text == "1060")
flush()
assert(find("tall") == root and root.Text == "1115")
m.set_rows(responsive,{"New"})
assert(root.Text == "1116")
layer.resized:fire()
second.DescendantRemoving:fire(layer)
layer.Parent = nil
flush()
assert(not live[layer] and not next(layer.resized.handlers) and find("wide").Text == "1061")
stale()
assert(#deferred == 0)
-- A manual update can replace a detached screen before the deferred
-- ancestry observer runs. Its new resize signal must still be owned.
local detached = assert(find("Ocean"))
second.DescendantRemoving:fire(detached)
detached.Parent = nil
m.slots(responsive)
flush()
local replacement = assert(find("Ocean"))
assert(not live[detached] and not next(detached.resized.handlers) and replacement ~= detached)
assert(find("Vacancy") and next(replacement.resized.handlers))
replacement.AbsoluteSize = rbx.Vector2.new(332,666)
replacement.resized:fire()
flush()
assert(find("tall").Text == "999" and not find("Vacancy"))
find("Ocean").resized:fire()
m.hide(responsive)
flush()
assert(not next(live) and not next(tweens) and listeners == 0)
print("confirmed")
