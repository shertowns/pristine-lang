local fs = require("@lune/fs")
local luau = require("@lune/luau")
local roblox = require("@lune/roblox")
local task = require("@lune/task")

local function signal()
    local s = {connections = {}, connected = 0, disconnected = 0}
    function s:Connect(invoke)
        local c = {}
        self.connections[c] = invoke
        self.connected += 1
        function c:Disconnect()
            assert(s.connections[c], "disconnected twice")
            s.connections[c] = nil
            s.disconnected += 1
        end
        return c
    end
    function s:fire(...)
        for _, invoke in self.connections do invoke(...) end
    end
    return s
end

local function exercise(linked)
    local instances = {}
    local function instance(class, name, parent)
        local obj = {Name=name, Parent=parent, children={}}
        instances[obj] = true
        if parent then table.insert(parent.children, obj) end
        function obj:IsA(wanted)
            return wanted == class or (class == "Part" and wanted == "BasePart")
                or (class == "TextButton" and (wanted == "GuiButton" or wanted == "GuiObject"))
                or (class == "Frame" and wanted == "GuiObject")
        end
        function obj:IsDescendantOf(root)
            local p = self.Parent
            while p and p ~= root do p = p.Parent end
            return p ~= nil
        end
        function obj:GetChildren() return self.children end
        function obj:FindFirstChildOfClass(wanted)
            for _, item in self.children do if item:IsA(wanted) then return item end end
        end
        return obj
    end
    local world = instance("Workspace", "Workspace")
    local changed, input = signal(), signal()
    function world:GetPropertyChangedSignal(name)
        assert(name == "CurrentCamera")
        return changed
    end
    world.ChildAdded, world.ChildRemoved = signal(), signal()
    local player = instance("Player", "LocalPlayer")
    local playerGui = instance("PlayerGui", "PlayerGui", player)
    local panel = instance("Frame", "Panel", playerGui)
    local button = instance("TextButton", "Button", panel)
    button.Activated = signal()
    panel.Visible = false
    player.Character = instance("Model", "Avatar", world)
    local humanoid = instance("Humanoid", "Humanoid", player.Character)
    local target = instance("Part", "Target", world)
    local previous = instance("Part", "Previous", world)
    local first = instance("Camera", "First", world)
    local second = instance("Camera", "Second", world)
    first.CameraType, first.CameraSubject = "Track", humanoid
    second.CameraType, second.CameraSubject = "Scriptable", previous
    world.CurrentCamera = first

    local tree = roblox.deserializePlace(fs.readFile("client.rbxlx"))
    local services = {
        Workspace=world, RunService={IsClient=function() return true end},
        Players={LocalPlayer=player}, UserInputService={InputBegan=input},
        ReplicatedFirst={WaitForChild=function(_, name) return tree.ReplicatedFirst[name] end},
    }
    local env = {
        game={GetService=function(_, name) return assert(services[name], name) end},
        task=task, warn=error, Enum={CameraType={Custom="Custom"}},
        typeof=function(v) return if instances[v] then "Instance" else typeof(v) end,
    }
    local function loadModule(source, name)
        return luau.load(luau.compile(source, {optimizationLevel=2}), {
            environment=env, injectGlobals=true, debugName=name,
        })()
    end
    local loaded = {}
    env.require = function(inst)
        if not loaded[inst] then loaded[inst] = loadModule(inst.Source, inst.Name) end
        return loaded[inst]
    end
    local api
    if linked then
        loadModule(tree.ReplicatedFirst.Boot.Source, "Boot")
        api = assert(loaded[tree.ReplicatedFirst.Consumer])
        assert(loaded[tree.ReplicatedFirst.Client], "catalog module did not link")
    else
        api = loadModule(fs.readFile("standalone.luau"), "standalone")
    end

    local wrap = api["$clientHandle"]
    local part = assert(wrap("BasePart", target))
    assert(part ~= target and api.lookup("Target") == part)
    assert(not api.lookup("First") and not api.lookup("Missing"))
    instance("Part", "Target", world)
    assert(not api.lookup("Target"), "ambiguous name must not select a child")
    assert(not wrap("BasePart", humanoid) and not wrap("BasePart", {ClassName="Part"}))
    assert(not wrap("GuiButton", instance("TextButton", "Foreign")) and not pcall(api.follow, target))
    assert(api.current() == wrap("CameraSubject", humanoid))
    local follow = api.follow(part)
    assert(first.CameraType == "Custom" and first.CameraSubject == target)
    world.CurrentCamera = second
    changed:fire()
    assert(first.CameraType == "Track" and first.CameraSubject == humanoid)
    assert(second.CameraType == "Custom" and second.CameraSubject == target)
    api.stop(follow)
    assert(second.CameraType == "Scriptable" and second.CameraSubject == previous)
    assert(changed.connected == 1 and changed.disconnected == 1)

    -- A loading screen can temporarily remove CurrentCamera. The newest follow
    -- wins once a camera appears, even when the older follow ends first.
    world.CurrentCamera = nil
    local older = api.follow(part)
    local newer = api.follow(assert(wrap("BasePart", previous)))
    assert(api.current() == nil)
    world.CurrentCamera = first
    changed:fire()
    assert(first.CameraSubject == previous)
    api.stop(older)
    assert(first.CameraSubject == previous)
    world.CurrentCamera = nil
    changed:fire()
    assert(first.CameraType == "Track" and first.CameraSubject == humanoid)
    world.CurrentCamera = first
    changed:fire()
    assert(first.CameraSubject == previous)
    api.stop(newer)
    assert(first.CameraType == "Track" and first.CameraSubject == humanoid)
    assert(changed.connected == 2 and changed.disconnected == 2)

    -- During a respawn the old character model can leave the world with
    -- its Humanoid still attached. Cleanup should select the new character.
    local respawnFollow = api.follow(part)
    player.Character.Parent = nil
    player.Character = instance("Model", "RespawnedAvatar", world)
    local replacementHumanoid = instance("Humanoid", "Humanoid", player.Character)
    api.stop(respawnFollow)
    assert(first.CameraType == "Track" and first.CameraSubject == replacementHumanoid,
        "cleanup restored a Humanoid inside a detached character")
    assert(changed.connected == 3 and changed.disconnected == 3)

    local activation = api.button(assert(wrap("GuiButton", button)))
    local hierarchy = api.children(assert(wrap("ClientNode", world)))
    local camera = api.camera()
    local keyboard = api.input()
    local key = {UserInputType={Name="Keyboard"}, KeyCode={Name="F"}}
    for _, s in {button.Activated, world.ChildAdded, world.ChildRemoved, changed} do
        assert(not panel.Visible)
        s:fire()
        assert(panel.Visible)
        s:fire()
    end
    input:fire(key, true)
    assert(not panel.Visible)
    input:fire({UserInputType={Name="MouseButton1"}, KeyCode={Name="F"}}, false)
    assert(not panel.Visible)
    input:fire({UserInputType={Name="Keyboard"}, KeyCode={Name="G"}}, false)
    assert(not panel.Visible)
    input:fire(key, false)
    assert(panel.Visible)
    api.stop(keyboard)
    api.stop(camera)
    api.stop(hierarchy)
    api.stop(activation)
    for _, s in {button.Activated, world.ChildAdded, world.ChildRemoved, changed, input} do
        assert(s.connected == (if s == changed then 4 else 1))
        assert(s.disconnected == s.connected and next(s.connections) == nil)
        s:fire(key, false)
        assert(panel.Visible)
    end
end

exercise(false)
exercise(true)
