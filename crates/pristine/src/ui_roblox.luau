-- GUI lookup is non-yielding and only happens when presenting a view.
local ui_host = (function()
    return {
        screen = function(): any
            local player = game:GetService("Players").LocalPlayer
            local parent = if player then player:FindFirstChildOfClass("PlayerGui") else nil
            if not parent then return nil end
            local screen = Instance.new("ScreenGui")
            screen.Name = "PristineUI"
            screen.ResetOnSpawn = false
            screen.Parent = parent
            return screen
        end,
        create = function(kind: string, parent: any): any
            local raw: any = if kind == "text" then Instance.new("TextLabel") else Instance.new("Frame")
            raw.Name = kind
            raw.BackgroundTransparency = 1
            raw.Size = UDim2.fromOffset(0, 0)
            raw.AutomaticSize = Enum.AutomaticSize.XY
            local layout = Instance.new("UIListLayout")
            layout.FillDirection = if kind == "row" then Enum.FillDirection.Horizontal else Enum.FillDirection.Vertical
            layout.SortOrder = Enum.SortOrder.LayoutOrder
            layout.Parent = raw
            local pad = Instance.new("UIPadding")
            pad.Parent = raw
            raw.Parent = parent
            return raw
        end,
        update = function(raw: any, label: string, order: number, padding: number)
            raw.LayoutOrder = order
            if raw:IsA("TextLabel") then raw.Text = label end
            local offset = UDim.new(0, padding)
            local pad = raw.UIPadding
            pad.PaddingTop = offset
            pad.PaddingBottom = offset
            pad.PaddingLeft = offset
            pad.PaddingRight = offset
        end,
        connect = function(raw: any, invoke: () -> ()): () -> ()
            raw.Active = true
            local connection = raw.InputBegan:Connect(function() invoke() end)
            return function() connection:Disconnect() end
        end,
        destroy = function(raw: any) raw:Destroy() end,
    }
end)()
