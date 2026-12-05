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

    local function applyScreen(screen: any, cfg: any)
        if not cfg then return end
        screen.Name = cfg.name
        screen.DisplayOrder = cfg.displayOrder
        screen.ResetOnSpawn = cfg.resetOnSpawn
    end

    return {
        screen = function(cfg: any): any
            local player = game:GetService("Players").LocalPlayer
            local parent = if player then player:FindFirstChildOfClass("PlayerGui") else nil
            if not parent then return nil end
            local screen = Instance.new("ScreenGui")
            screen.Name = if cfg then cfg.name else "PristineUI"
            screen.DisplayOrder = if cfg then cfg.displayOrder else 0
            screen.ResetOnSpawn = if cfg then cfg.resetOnSpawn else false
            screen.Parent = parent
            return screen
        end,
        updateScreen = applyScreen,
        create = function(kind: string, parent: any): any
            local class = if kind == "text" then "TextLabel"
                elseif kind == "button" then "TextButton"
                elseif kind == "text_input" then "TextBox"
                elseif kind == "image" then "ImageLabel"
                elseif kind == "image_button" then "ImageButton"
                elseif kind == "canvas" then "CanvasGroup"
                elseif kind == "scroll" then "ScrollingFrame"
                else "Frame"
            local raw: any = Instance.new(class)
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
        update = function(raw: any, spec: any, order: number)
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

            if spec.position then
                raw.Position = toUDim2(spec.position)
                m.hadPos = true
            elseif m.hadPos then
                raw.Position = UDim2.fromOffset(0, 0)
                m.hadPos = nil
            end

            if spec.anchor then
                if not m.hadAnchor then m.defaultAnchor = raw.AnchorPoint end
                raw.AnchorPoint = toVector2(spec.anchor)
                m.hadAnchor = true
            elseif m.hadAnchor then
                raw.AnchorPoint = m.defaultAnchor
                m.defaultAnchor = nil
                m.hadAnchor = nil
            end

            if spec.zIndex ~= nil then
                raw.ZIndex = spec.zIndex
                m.hadZIndex = true
            elseif m.hadZIndex then
                raw.ZIndex = 1
                m.hadZIndex = nil
            end

            if spec.clips ~= nil then
                raw.ClipsDescendants = spec.clips
                m.hadClips = true
            elseif m.hadClips then
                raw.ClipsDescendants = false
                m.hadClips = nil
            end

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
                if spec.alignH then
                    m.layout.HorizontalAlignment = toEnum("HorizontalAlignment", spec.alignH)
                    m.hadAlignH = true
                elseif m.hadAlignH then
                    m.layout.HorizontalAlignment = Enum.HorizontalAlignment.Left
                    m.hadAlignH = nil
                end
                if spec.alignV then
                    m.layout.VerticalAlignment = toEnum("VerticalAlignment", spec.alignV)
                    m.hadAlignV = true
                elseif m.hadAlignV then
                    m.layout.VerticalAlignment = Enum.VerticalAlignment.Top
                    m.hadAlignV = nil
                end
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

            if raw:IsA("CanvasGroup") then
                if spec.groupTransparency ~= nil then
                    raw.GroupTransparency = spec.groupTransparency
                    m.hadGroupTransparency = true
                elseif m.hadGroupTransparency then
                    raw.GroupTransparency = 0
                    m.hadGroupTransparency = nil
                end
            end

            if raw:IsA("ImageLabel") or raw:IsA("ImageButton") then
                raw.Image = if spec.image ~= nil then spec.image else ""
                if spec.imageColor then
                    raw.ImageColor3 = toColor3(spec.imageColor)
                    m.hadImageColor = true
                elseif m.hadImageColor then
                    raw.ImageColor3 = Color3.fromRGB(255, 255, 255)
                    m.hadImageColor = nil
                end
                if spec.imageTransparency ~= nil then
                    raw.ImageTransparency = spec.imageTransparency
                    m.hadImageTransparency = true
                elseif m.hadImageTransparency then
                    raw.ImageTransparency = 0
                    m.hadImageTransparency = nil
                end
                if spec.scaleType then
                    raw.ScaleType = toEnum("ScaleType", spec.scaleType)
                    m.hadScaleType = true
                elseif m.hadScaleType then
                    raw.ScaleType = Enum.ScaleType.Stretch
                    m.hadScaleType = nil
                end
            end

            if raw:IsA("TextLabel") or raw:IsA("TextButton") or raw:IsA("TextBox") then
                if raw:IsA("TextBox") then
                    raw.PlaceholderText = if spec.placeholder ~= nil then spec.placeholder else ""
                    if spec.value ~= nil and raw.Text ~= spec.value then
                        raw.Text = spec.value
                    end
                    if spec.clearOnFocus ~= nil then
                        raw.ClearTextOnFocus = spec.clearOnFocus
                        m.hadClearOnFocus = true
                    elseif m.hadClearOnFocus then
                        raw.ClearTextOnFocus = true
                        m.hadClearOnFocus = nil
                    end
                else
                    raw.Text = spec.text
                end
                if spec.textColor then
                    if not m.hadTextColor then m.defaultTextColor = raw.TextColor3 end
                    raw.TextColor3 = toColor3(spec.textColor)
                    m.hadTextColor = true
                elseif m.hadTextColor then
                    raw.TextColor3 = m.defaultTextColor
                    m.defaultTextColor = nil
                    m.hadTextColor = nil
                end
                if spec.textSize ~= nil then
                    raw.TextSize = spec.textSize
                    m.hadTextSize = true
                elseif m.hadTextSize then
                    raw.TextSize = 14
                    m.hadTextSize = nil
                end
                if spec.font then
                    if not m.hadFont then
                        m.defaultFont = raw.FontFace
                    end
                    raw.FontFace = toFont(spec.font)
                    m.hadFont = true
                elseif m.hadFont then
                    raw.FontFace = m.defaultFont
                    m.defaultFont = nil
                    m.hadFont = nil
                end
                if spec.textAlign then
                    raw.TextXAlignment = toEnum("TextXAlignment", spec.textAlign)
                    m.hadTextAlign = true
                elseif m.hadTextAlign then
                    raw.TextXAlignment = Enum.TextXAlignment.Center
                    m.hadTextAlign = nil
                end
                if spec.textYAlign then
                    raw.TextYAlignment = toEnum("TextYAlignment", spec.textYAlign)
                    m.hadTextYAlign = true
                elseif m.hadTextYAlign then
                    raw.TextYAlignment = Enum.TextYAlignment.Center
                    m.hadTextYAlign = nil
                end
                if spec.textWrapped ~= nil then
                    raw.TextWrapped = spec.textWrapped
                    m.hadTextWrapped = true
                elseif m.hadTextWrapped then
                    raw.TextWrapped = false
                    m.hadTextWrapped = nil
                end
                if spec.textScaled ~= nil then
                    raw.TextScaled = spec.textScaled
                    m.hadTextScaled = true
                elseif m.hadTextScaled then
                    raw.TextScaled = false
                    m.hadTextScaled = nil
                end
                if spec.textTransparency ~= nil then
                    raw.TextTransparency = spec.textTransparency
                    m.hadTextTransparency = true
                elseif m.hadTextTransparency then
                    raw.TextTransparency = 0
                    m.hadTextTransparency = nil
                end
            end
        end,
        connect = function(raw: any, event: string, invoke: (...any) -> ()): () -> ()
            if event == "input" then
                raw.Active = true
                local c = raw.InputBegan:Connect(function() invoke() end)
                return function() c:Disconnect() end
            elseif event == "click" then
                if raw:IsA("GuiButton") or raw:IsA("TextButton") then
                    local c = raw.Activated:Connect(function() invoke() end)
                    return function() c:Disconnect() end
                end
                raw.Active = true
                local c = raw.InputBegan:Connect(function() invoke() end)
                return function() c:Disconnect() end
            elseif event == "hover" then
                local enter = raw.MouseEnter:Connect(function() invoke(true) end)
                local ok, leave = pcall(function() return raw.MouseLeave:Connect(function() invoke(false) end) end)
                if not ok then enter:Disconnect(); error(leave, 0) end
                return function() enter:Disconnect(); leave:Disconnect() end
            elseif event == "press" then
                if raw:IsA("GuiButton") or raw:IsA("TextButton") then
                    local down = raw.MouseButton1Down:Connect(function() invoke(true) end)
                    local ok, up = pcall(function() return raw.MouseButton1Up:Connect(function() invoke(false) end) end)
                    if not ok then down:Disconnect(); error(up, 0) end
                    return function() down:Disconnect(); up:Disconnect() end
                end
                raw.Active = true
                local down = raw.InputBegan:Connect(function() invoke(true) end)
                local ok, up = pcall(function() return raw.InputEnded:Connect(function() invoke(false) end) end)
                if not ok then down:Disconnect(); error(up, 0) end
                return function() down:Disconnect(); up:Disconnect() end
            elseif event == "text_change" then
                if raw:IsA("TextBox") then
                    local c = raw:GetPropertyChangedSignal("Text"):Connect(function() invoke(raw.Text) end)
                    return function() c:Disconnect() end
                end
                return function() end
            elseif event == "submit" then
                if raw:IsA("TextBox") then
                    local c = raw.FocusLost:Connect(function(enterPressed: boolean) invoke(enterPressed == true) end)
                    return function() c:Disconnect() end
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
