-- GUI lookup is non-yielding and only happens when presenting a view.
-- Uses Roblox globals directly and shares engine.spatial converters.
local ui_host = (function()
    local meta: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any

    local function spatial(): any
        local s: any = state
        return assert(s.engine and s.engine.spatial, "UI datatype conversion requires engine.spatial")
    end
    local function toColor3(c: any): any return spatial().toColor3(c) end
    local function toVector2(v: any): any return spatial().toVector2(v) end
    local function toUDim(u: any): any return spatial().toUDim(u) end
    local function toUDim2(u: any): any return spatial().toUDim2(u) end
    local function toEnum(family: string, item: any): any
        return assert(spatial().toEnum(family, item), "unknown Roblox enum value")
    end
    local function toFont(f: any): any return assert(spatial().toFont(f), "invalid Font value") end

    local NONE = table.freeze({})
    local CLASSES: {[string]: string} = {
        text = "TextLabel", button = "TextButton", text_input = "TextBox",
        image = "ImageLabel", image_button = "ImageButton", canvas = "CanvasGroup", scroll = "ScrollingFrame",
    }

    local function syncProp(target: any, m: any, prop: string, val: any, default: any)
        if val ~= nil then
            target[prop] = val
            m[prop] = true
        elseif m[prop] then
            target[prop] = default
            m[prop] = nil
        end
    end
    local function syncCapturedProp(target: any, m: any, prop: string, val: any, conv: (any) -> any)
        if val then
            if m[prop] == nil then
                local cur = target[prop]
                m[prop] = if cur == nil then NONE else cur
            end
            target[prop] = conv(val)
        elseif m[prop] ~= nil then
            target[prop] = if m[prop] == NONE then nil else m[prop]
            m[prop] = nil
        end
    end
    local function applyConstraints(raw: any, m: any, spec: any)
        if spec.aspect then
            local inst: any = m.aspect
            if not inst then
                inst = Instance.new("UIAspectRatioConstraint")
                inst.AspectType = Enum.AspectType.FitWithinMaxSize
                inst.Parent = raw
                m.aspect = inst
            end
            inst.AspectRatio = spec.aspect
        elseif m.aspect then
            m.aspect:Destroy()
            m.aspect = nil
        end
        if spec.maxSize then
            local inst: any = m.maxSize
            if not inst then
                inst = Instance.new("UISizeConstraint")
                inst.Parent = raw
                m.maxSize = inst
            end
            inst.MaxSize = Vector2.new(spec.maxSize[1],spec.maxSize[2])
        elseif m.maxSize then
            m.maxSize:Destroy()
            m.maxSize = nil
        end
        if spec.textLimits then
            local inst: any = m.textLimits
            if not inst then
                inst = Instance.new("UITextSizeConstraint")
                inst.Parent = raw
                m.textLimits = inst
            end
            -- A new ceiling can be below the previous floor.
            if inst.MinTextSize > spec.textLimits[2] then inst.MinTextSize = 1 end
            inst.MaxTextSize = spec.textLimits[2]
            inst.MinTextSize = spec.textLimits[1]
        elseif m.textLimits then
            m.textLimits:Destroy()
            m.textLimits = nil
        end
    end
    local function conn1(sig: any, cb: (...any) -> ()): () -> ()
        local c = sig:Connect(cb)
        return function() c:Disconnect() end
    end
    local function conn2(sig1: any, sig2: any, invoke: (...any) -> ()): () -> ()
        local c1 = sig1:Connect(function() invoke(true) end)
        local ok, c2 = pcall(function() return sig2:Connect(function() invoke(false) end) end)
        if not ok then c1:Disconnect(); error(c2, 0) end
        return function() c1:Disconnect(); c2:Disconnect() end
    end

    local function applyScreen(screen: any, cfg: any)
        if not cfg then return end
        screen.Name = cfg.name
        screen.DisplayOrder = cfg.displayOrder
        screen.ResetOnSpawn = cfg.resetOnSpawn
        if cfg.fullBleed ~= nil then
            screen.ScreenInsets = if cfg.fullBleed then Enum.ScreenInsets.None else Enum.ScreenInsets.CoreUISafeInsets
            screen.ClipToDeviceSafeArea = not cfg.fullBleed
        end
    end

    local function attached(screen: any): boolean
        local owner: {gui: {Parent: unknown}, parent: unknown, player: unknown}? = meta[screen]
        return owner ~= nil and screen.Parent == owner.gui and owner.gui.Parent == owner.parent
            and game:GetService("Players").LocalPlayer == owner.player
    end
    -- Watch the parent, not the ScreenGui which can be destroyed before
    -- deferred signals dispatch. Coalesce changes until the hierarchy settles.
    local function watchGui(getScreen: () -> any, refresh: () -> ()): () -> ()
        local players = game:GetService("Players")
        local connections: {any} = {}
        local active, pending = true, false
        local player: any = nil
        local function clear()
            for _, c in connections do c:Disconnect() end
            table.clear(connections)
        end
        local function stop()
            active = false
            clear()
        end
        local observe: () -> ()
        local function changed()
            if pending or not active then return end
            pending = true
            task.defer(function()
                pending = false
                if not active then return end
                if players.LocalPlayer ~= player then observe() end
                if not attached(getScreen()) then refresh() end
            end)
        end
        observe = function()
            clear()
            player = players.LocalPlayer
            local function on(signal: any, handler: any)
                local connection = signal:Connect(handler)
                table.insert(connections,connection)
            end
            on(players:GetPropertyChangedSignal("LocalPlayer"),changed)
            if player then
                local function gui(child: any)
                    if child:IsA("PlayerGui") then changed() end
                end
                on(player.ChildAdded,gui)
                on(player.ChildRemoved,gui)
                on(player.DescendantRemoving,function(child: any)
                    if child == getScreen() then changed() end
                end)
            end
        end
        local ok, err = pcall(function() observe(); return true end)
        if not ok then stop(); error(err,0) end
        return stop
    end
    local function watchSize(screen: any, refresh: () -> ()): () -> ()
        local active, pending = true, false
        local connection = screen:GetPropertyChangedSignal("AbsoluteSize"):Connect(function()
            if not active or pending then return end
            pending = true
            task.defer(function()
                pending = false
                if active and attached(screen) then refresh() end
            end)
        end)
        return function() active = false; connection:Disconnect() end
    end

    local function fade(raw: any, entering: boolean, target: number, duration: number, done: () -> ()): () -> ()
        if entering then raw.GroupTransparency = 1 end
        local tween = game:GetService("TweenService"):Create(raw,
            TweenInfo.new(duration,Enum.EasingStyle.Quad,Enum.EasingDirection.Out),
            {GroupTransparency=target})
        local connection: any = nil
        local live = true
        local function finish(cancel: boolean)
            if not live then return end
            live = false
            if connection then connection:Disconnect() end
            if cancel then tween:Cancel() end
            tween:Destroy()
            if not cancel then done() end
        end
        local ok, err = pcall(function()
            connection = tween.Completed:Connect(function() finish(false) end)
            tween:Play()
            return true
        end)
        if not ok then finish(true); error(err,0) end
        return function() finish(true) end
    end

    return {
        watchGui = watchGui, attached = attached, fade = fade,
        watchSize = watchSize,
        size = function(screen: any): (number,number)
            local size = screen.AbsoluteSize
            return math.floor(size.X + 0.5), math.floor(size.Y + 0.5)
        end,
        screen = function(cfg: any): any
            local player = game:GetService("Players").LocalPlayer
            local parent = if player then player:FindFirstChildOfClass("PlayerGui") else nil
            if not parent then return nil end
            local screen = Instance.new("ScreenGui")
            screen.ZIndexBehavior = Enum.ZIndexBehavior.Sibling
            applyScreen(screen,cfg)
            meta[screen] = {gui=parent,parent=parent.Parent,player=player}
            screen.Parent = parent
            return screen
        end,
        updateScreen = applyScreen,
        create = function(kind: string, parent: any): any
            local raw: any = Instance.new(CLASSES[kind] or "Frame")
            raw.Name = kind
            raw.BackgroundTransparency = 1
            raw.BorderSizePixel = 0
            raw.Size = UDim2.fromOffset(0, 0)
            raw.AutomaticSize = Enum.AutomaticSize.XY
            local entry: any = {}
            if kind == "row" or kind == "column" or kind == "scroll" then
                local layout = Instance.new("UIListLayout")
                layout.FillDirection = if kind == "row" then Enum.FillDirection.Horizontal else Enum.FillDirection.Vertical
                layout.SortOrder = Enum.SortOrder.LayoutOrder
                layout.Parent = raw
                entry.layout = layout
                if kind == "scroll" then
                    raw.CanvasSize = UDim2.fromOffset(0, 0)
                    raw.AutomaticCanvasSize = Enum.AutomaticSize.Y
                end
            end
            meta[raw] = entry
            raw.Parent = parent
            return raw
        end,
        update = function(raw: any, spec: any, order: number, moving: boolean)
            local m = meta[raw]
            raw.LayoutOrder = order
            raw.Name = if spec.name ~= nil then spec.name else spec.kind
            raw.Visible = spec.visible

            if spec.spacerSize then
                raw.AutomaticSize = Enum.AutomaticSize.None
                raw.Size = UDim2.fromOffset(spec.spacerSize[1], spec.spacerSize[2])
            elseif spec.size then
                raw.AutomaticSize = Enum.AutomaticSize.None
                raw.Size = toUDim2(spec.size)
            else
                raw.AutomaticSize = Enum.AutomaticSize.XY
                raw.Size = UDim2.fromOffset(0, 0)
            end

            syncProp(raw, m, "Position", spec.position and toUDim2(spec.position), m.Position and UDim2.fromOffset(0, 0))
            syncCapturedProp(raw, m, "AnchorPoint", spec.anchor, toVector2)
            syncProp(raw, m, "ZIndex", spec.zIndex, 1)
            syncProp(raw, m, "ClipsDescendants", spec.clips, false)

            if spec.background then
                raw.BackgroundColor3 = toColor3(spec.background.color)
                raw.BackgroundTransparency = spec.background.transparency
                m.hadBg = true
            elseif m.hadBg then
                raw.BackgroundTransparency = 1
                m.hadBg = nil
            end

            if m.layout then
                m.layout.Padding = UDim.new(0, spec.gap)
                syncProp(m.layout, m, "HorizontalAlignment", spec.alignH and toEnum("HorizontalAlignment", spec.alignH), m.HorizontalAlignment and Enum.HorizontalAlignment.Left)
                syncProp(m.layout, m, "VerticalAlignment", spec.alignV and toEnum("VerticalAlignment", spec.alignV), m.VerticalAlignment and Enum.VerticalAlignment.Top)
            end

            local pad = spec.padding
            if pad.top > 0 or pad.right > 0 or pad.bottom > 0 or pad.left > 0 then
                local inst: any = m.pad
                if not inst then
                    inst = Instance.new("UIPadding")
                    inst.Parent = raw
                    m.pad = inst
                end
                inst.PaddingTop = UDim.new(0, pad.top)
                inst.PaddingRight = UDim.new(0, pad.right)
                inst.PaddingBottom = UDim.new(0, pad.bottom)
                inst.PaddingLeft = UDim.new(0, pad.left)
            elseif m.pad then
                m.pad:Destroy()
                m.pad = nil
            end

            applyConstraints(raw,m,spec)
            if spec.corner then
                local inst: any = m.corner
                if not inst then
                    inst = Instance.new("UICorner")
                    inst.Parent = raw
                    m.corner = inst
                end
                inst.CornerRadius = toUDim(spec.corner)
            elseif m.corner then
                m.corner:Destroy()
                m.corner = nil
            end

            if spec.stroke then
                local inst: any = m.stroke
                if not inst then
                    inst = Instance.new("UIStroke")
                    inst.Parent = raw
                    m.stroke = inst
                    m.strokeProps = {}
                end
                local applied = m.strokeProps :: {[string]: any}
                local targetName = if spec.strokeName ~= nil then spec.strokeName else "UIStroke"
                local nextProps: {[string]: any} = {
                    Name = targetName,
                    Color = toColor3(spec.stroke.color),
                    Thickness = spec.stroke.thickness,
                    Transparency = spec.stroke.transparency,
                    ApplyStrokeMode = toEnum("ApplyStrokeMode", spec.stroke.mode),
                    BorderStrokePosition = toEnum("BorderStrokePosition", spec.stroke.position),
                }
                for key, value in nextProps do
                    if applied[key] ~= value then
                        inst[key] = value
                        applied[key] = value
                    end
                end
            elseif m.stroke then
                m.stroke:Destroy()
                m.stroke = nil
                m.strokeProps = nil
            end

            if raw:IsA("CanvasGroup") and not moving then
                raw.GroupTransparency = spec.groupTransparency or 0
            end

            if raw:IsA("ImageLabel") or raw:IsA("ImageButton") then
                raw.Image = if spec.image ~= nil then spec.image else ""
                syncProp(raw, m, "ImageColor3", spec.imageColor and toColor3(spec.imageColor), m.ImageColor3 and Color3.fromRGB(255, 255, 255))
                syncProp(raw, m, "ImageTransparency", spec.imageTransparency, 0)
                syncProp(raw, m, "ScaleType", spec.scaleType and toEnum("ScaleType", spec.scaleType), m.ScaleType and Enum.ScaleType.Stretch)
            end

            if raw:IsA("TextLabel") or raw:IsA("TextButton") or raw:IsA("TextBox") then
                if raw:IsA("TextBox") then
                    raw.PlaceholderText = if spec.placeholder ~= nil then spec.placeholder else ""
                    if spec.value ~= nil and raw.Text ~= spec.value then
                        raw.Text = spec.value
                    end
                    syncProp(raw, m, "ClearTextOnFocus", spec.clearOnFocus, true)
                else
                    raw.Text = spec.text
                end
                syncCapturedProp(raw, m, "TextColor3", spec.textColor, toColor3)
                syncProp(raw, m, "TextSize", spec.textSize, 14)
                syncCapturedProp(raw, m, "FontFace", spec.font, toFont)
                syncProp(raw, m, "TextXAlignment", spec.textAlign and toEnum("TextXAlignment", spec.textAlign), m.TextXAlignment and Enum.TextXAlignment.Center)
                syncProp(raw, m, "TextYAlignment", spec.textYAlign and toEnum("TextYAlignment", spec.textYAlign), m.TextYAlignment and Enum.TextYAlignment.Center)
                syncProp(raw, m, "TextWrapped", spec.textWrapped, false)
                syncProp(raw, m, "TextScaled", spec.textScaled, false)
                syncProp(raw, m, "TextTransparency", spec.textTransparency, 0)
            end
        end,
        connect = function(raw: any, event: string, invoke: (...any) -> ()): () -> ()
            if event == "input" then
                raw.Active = true
                return conn1(raw.InputBegan, function() invoke() end)
            elseif event == "click" then
                if raw:IsA("GuiButton") or raw:IsA("TextButton") then
                    return conn1(raw.Activated, function() invoke() end)
                end
                raw.Active = true
                return conn1(raw.InputBegan, function() invoke() end)
            elseif event == "hover" then
                return conn2(raw.MouseEnter, raw.MouseLeave, invoke)
            elseif event == "press" then
                if raw:IsA("GuiButton") or raw:IsA("TextButton") then
                    return conn2(raw.MouseButton1Down, raw.MouseButton1Up, invoke)
                end
                raw.Active = true
                return conn2(raw.InputBegan, raw.InputEnded, invoke)
            elseif event == "text_change" then
                if raw:IsA("TextBox") then
                    return conn1(raw:GetPropertyChangedSignal("Text"), function() invoke(raw.Text) end)
                end
                return function() end
            elseif event == "submit" then
                if raw:IsA("TextBox") then
                    return conn1(raw.FocusLost, function(enterPressed: boolean) invoke(enterPressed == true) end)
                end
                return function() end
            end
            error("unknown UI event " .. event, 0)
        end,
        destroy = function(raw: any)
            meta[raw] = nil
            raw:Destroy()
        end,
    }
end)()
