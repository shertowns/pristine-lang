local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")

local function makeSignal()
    local s = {handlers = {}, connected = 0, disconnected = 0}
    function s:Connect(fn)
        local token = {}
        self.handlers[token] = fn
        self.connected += 1
        return {
            Disconnect = function()
                assert(s.handlers[token], "disconnected twice")
                s.handlers[token] = nil
                s.disconnected += 1
            end,
        }
    end
    function s:fire(...)
        local list = {}
        for _, fn in self.handlers do table.insert(list, fn) end
        for _, fn in list do fn(...) end
    end
    return s
end

local function run(availableAt)
    local place = rbx.deserializePlace(fs.readFile("hud.rbxlx"))
    local deferred, timers, cache = {}, {}, {}
    local wrappers, realByWrap = {}, {}
    local signals = {}
    local requests = 0
    local gui = rbx.Instance.new("Folder")
    gui.Name = "PlayerGui"

    local function newProxy(class)
        -- Real @lune/roblox Instance validates every Roblox property and EnumItem type.
        local real = rbx.Instance.new(class)
        local ownSignals = {}
        for _, name in {"Activated", "MouseEnter", "MouseLeave", "MouseButton1Down", "MouseButton1Up", "InputBegan", "InputEnded"} do
            local sig = makeSignal()
            ownSignals[name] = sig
            table.insert(signals, sig)
        end
        local state = {
            real = real,
            class = class,
            destroyed = false,
            children = {},
            parent = nil,
            signals = ownSignals,
        }
        local proxy = {}
        realByWrap[proxy] = state
        table.insert(wrappers, proxy)
        setmetatable(proxy, {
            __index = function(_, key)
                if ownSignals[key] then return ownSignals[key] end
                if key == "ClassName" then return class end
                if key == "IsA" then return function(_, name) return real:IsA(name) end end
                if key == "Destroy" then
                    return function()
                        state.destroyed = true
                        if state.parent then
                            local idx = table.find(state.parent.children, proxy)
                            if idx then table.remove(state.parent.children, idx) end
                            state.parent = nil
                        end
                        real:Destroy()
                    end
                end
                if key == "Parent" then return state.parent or real.Parent end
                return real[key]
            end,
            __newindex = function(_, key, value)
                if key == "Parent" then
                    if state.parent then
                        local idx = table.find(state.parent.children, proxy)
                        if idx then table.remove(state.parent.children, idx) end
                    end
                    if value == nil then
                        state.parent = nil
                        real.Parent = nil
                    elseif realByWrap[value] then
                        state.parent = realByWrap[value]
                        table.insert(state.parent.children, proxy)
                        real.Parent = state.parent.real
                    else
                        state.parent = nil
                        real.Parent = value
                    end
                    return
                end
                real[key] = value
            end,
        })
        return proxy
    end

    local player = {
        ChildAdded=makeSignal(),ChildRemoved=makeSignal(),DescendantRemoving=makeSignal(),
        FindFirstChildOfClass = function(_, class)
            assert(class == "PlayerGui")
            requests += 1
            return if requests >= availableAt then gui else nil
        end,
    }
    local function wrapPlace(inst)
        return {
            inst = inst,
            WaitForChild = function(_, name)
                return wrapPlace(assert(inst:FindFirstChild(name)))
            end,
        }
    end
    local env = {
        game = {
            GetService = function(_, service)
                if service == "Players" then return {LocalPlayer = player, GetPropertyChangedSignal=makeSignal} end
                return wrapPlace(place:GetService(service))
            end,
        },
        Instance = {new = newProxy},
        Color3 = rbx.Color3,
        Vector2 = rbx.Vector2,
        UDim = rbx.UDim,
        UDim2 = rbx.UDim2,
        Font = rbx.Font,
        Enum = rbx.Enum,
        task = {
            defer = function(step) table.insert(deferred, step) end,
            delay = function(_, fire) table.insert(timers, fire); return fire end,
            cancel = function(timer) table.remove(timers, assert(table.find(timers, timer))) end,
        },
        warn = function(...) error(table.concat({...}, " ")) end,
    }
    local function load(inst)
        return luau.load(luau.compile(inst.Source), {environment = env, injectGlobals = true})()
    end
    env.require = function(target)
        if not cache[target.inst] then cache[target.inst] = load(target.inst) end
        return cache[target.inst]
    end
    load(place.ReplicatedFirst.Boot)
    local elapsed = 0
    while #deferred > 0 or #timers > 0 do
        while #deferred > 0 do table.remove(deferred, 1)() end
        if #timers > 0 then
            elapsed += 1
            assert(elapsed <= 4, "retries must terminate")
            table.remove(timers, 1)()
        end
    end
    if availableAt > 5 then
        assert(#wrappers == 0)
        return
    end

    local function findByName(name)
        for _, w in wrappers do
            local st = realByWrap[w]
            if not st.destroyed and st.real.Name == name then return w, st end
        end
        error("missing instance " .. name)
    end
    local function findAllByName(name)
        local out = {}
        for _, w in wrappers do
            local st = realByWrap[w]
            if not st.destroyed and st.real.Name == name then table.insert(out, w) end
        end
        return out
    end

    local _, screenSt = findByName("QuestHud")
    assert(screenSt.class == "ScreenGui")
    assert(screenSt.real.DisplayOrder == 20 and screenSt.real.ResetOnSpawn == false)
    assert(screenSt.real.Parent == gui)

    local _, cardSt = findByName("QuestCard")
    assert(cardSt.class == "Frame" and cardSt.real.Visible == true)
    assert(cardSt.real.ZIndex == 10 and cardSt.real.ClipsDescendants == true)
    assert(cardSt.real.AnchorPoint == rbx.Vector2.new(0.5, 0.5))
    assert(cardSt.real.Size == rbx.UDim2.new(0, 320, 0, 260))

    local _, listSt = findByName("QuestList")
    assert(listSt.class == "ScrollingFrame" and listSt.real.AutomaticCanvasSize == rbx.Enum.AutomaticSize.Y)

    local _, headerTitleSt = findByName("HeaderTitle")
    assert(headerTitleSt.class == "TextLabel" and headerTitleSt.real.Text == "Quests")
    assert(headerTitleSt.real.TextSize == 20 and headerTitleSt.real.TextXAlignment == rbx.Enum.TextXAlignment.Left)

    local closeBtn, closeSt = findByName("CloseButton")
    assert(closeSt.class == "TextButton" and closeSt.real.Text == "X")
    local rimStroke, rimSt = findByName("RimStroke")
    assert(rimSt.class == "UIStroke" and rimSt.parent == closeSt)
    assert(rimSt.real.Color == rbx.Color3.fromRGB(255, 255, 255))
    assert(rimSt.real.ApplyStrokeMode == rbx.Enum.ApplyStrokeMode.Border)
    assert(rimSt.real.BorderStrokePosition == rbx.Enum.BorderStrokePosition.Inner)
    assert(math.abs(rimSt.real.Thickness - 2.0) < 1e-4)
    assert(math.abs(rimSt.real.Transparency - 0.35) < 1e-4)

    -- Hover and press mutate the exact same UIStroke instance in place.
    closeSt.signals.MouseEnter:fire()
    local rimAfterHover = findByName("RimStroke")
    assert(rawequal(rimAfterHover, rimStroke), "hover recreated UIStroke")
    assert(math.abs(rimSt.real.Transparency - 0.0) < 1e-4)
    assert(math.abs(closeSt.real.BackgroundTransparency - 0.05) < 1e-4)

    closeSt.signals.MouseButton1Down:fire()
    assert(rawequal(findByName("RimStroke"), rimStroke), "press recreated UIStroke")
    assert(math.abs(rimSt.real.Thickness - 1.5) < 1e-4)
    assert(math.abs(rimSt.real.Transparency - 0.52) < 1e-4)
    assert(math.abs(closeSt.real.BackgroundTransparency - 0.0) < 1e-4)

    closeSt.signals.MouseButton1Up:fire()
    closeSt.signals.MouseLeave:fire()
    assert(rawequal(findByName("RimStroke"), rimStroke), "leave recreated UIStroke")
    assert(math.abs(rimSt.real.Thickness - 2.0) < 1e-4)
    assert(math.abs(rimSt.real.Transparency - 0.35) < 1e-4)

    -- Clicking the second QuestRow moves ActiveRim from row 1 to row 2 in place.
    local rows = findAllByName("QuestRow")
    assert(#rows == 3)
    local _, initialActive = findByName("ActiveRim")
    assert(initialActive.parent == realByWrap[rows[1]])
    realByWrap[rows[2]].signals.InputBegan:fire()
    assert(initialActive.destroyed, "old ActiveRim should be destroyed")
    local _, movedActive = findByName("ActiveRim")
    assert(movedActive.parent == realByWrap[rows[2]])

    -- Clicking CloseButton hides QuestCard reactively via mount_state.
    closeSt.signals.Activated:fire()
    assert(cardSt.real.Visible == false)
    assert(closeBtn ~= nil)
end

run(1)
run(3)
run(math.huge)
