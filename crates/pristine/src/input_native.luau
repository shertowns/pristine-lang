-- Build a disabled context completely before exposing it to the client.
-- Register rollback for every allocation, including partially built bindings.
local function installInput(slot: any, keys: {any}, extra: any): () -> ()
    local service = clientService("UserInputService")
    local vectorType: string = "Vector2"
    local storage = clientService("ReplicatedStorage")
    local context: any = nil
    local action: any = nil
    local objects: {any} = {}
    local listeners: {any} = {}
    local window = true
    local editing = service:GetFocusedTextBox() ~= nil
    local accepting, disposed = false, false
    local function create(class: string): any
        local object = newInputInstance(class)
        table.insert(objects,object)
        return object
    end
    local function listen(signal: any, callback: any)
        local connection = signal:Connect(callback)
        table.insert(listeners,connection)
    end
    local function dispose()
        if disposed then return end
        disposed, accepting = true, false
        for _, connection in listeners do connection:Disconnect() end
        for i = #objects,1,-1 do objects[i]:Destroy() end
        table.clear(listeners)
        table.clear(objects)
    end
    local function lost()
        if disposed or not slot.active then return end
        accepting = false
        slot.detach()
    end
    local function parentBinding(binding: any)
        binding.Parent = action
        listen(binding.Destroying,lost)
        listen(binding.AncestryChanged,function()
            if binding.Parent ~= action then lost() end
        end)
    end
    local function refresh()
        if disposed or not slot.active then return end
        accepting = window and not editing
        context.Enabled = accepting
        if not accepting then slot.reset() end
    end
    local function receiving(): boolean
        if not accepting or disposed or not slot.active then return false end
        if context.Parent ~= storage or action.Parent ~= context
            or (not slot.direction and extra ~= nil and not valid(extra,"GuiButton")) then
            lost()
            return false
        end
        return service:GetFocusedTextBox() == nil
    end
    local function keyCode(key: any): any
        return assert(spatialApi.toEnum("KeyCode",key),"invalid KeyCode")
    end
    local function setup()
        context = create("InputContext")
        context.Enabled = false
        context.Name = slot.name
        context.Priority = slot.priority
        context.Sink = slot.sink
        action = create("InputAction")
        action.Name = slot.name
        local kinds = geometryTypes().Enum.InputActionType
        action.Type = if slot.direction then kinds.Direction2D else kinds.Bool
        action.Parent = context
        if slot.direction then
            if #keys == 4 then
                local binding = create("InputBinding")
                binding.Up, binding.Down = keyCode(keys[1]), keyCode(keys[2])
                binding.Left, binding.Right = keyCode(keys[3]), keyCode(keys[4])
                parentBinding(binding)
            end
            if extra ~= nil then
                local binding = create("InputBinding")
                binding.KeyCode = keyCode(extra)
                parentBinding(binding)
            end
            listen(action.StateChanged,function(value: any)
                if receiving() and typeof(value) == vectorType then slot.change(value.X,value.Y) end
            end)
        else
            for _, key in keys do
                local binding = create("InputBinding")
                binding.KeyCode = keyCode(key)
                parentBinding(binding)
            end
            if extra ~= nil then
                local button = adapterRaw(extra,"GuiButton")
                local binding = create("InputBinding")
                binding.UIButton = button
                parentBinding(binding)
                listen(button.Destroying,lost)
                listen(button.AncestryChanged,function()
                    if not disposed and not valid(extra,"GuiButton") then lost() end
                end)
            end
            listen(action.Pressed,function() if receiving() then slot.change(true,nil) end end)
            listen(action.Released,function() if not disposed then slot.reset() end end)
        end
        listen(service.WindowFocusReleased,function() window = false; refresh() end)
        listen(service.WindowFocused,function() window = true; editing = service:GetFocusedTextBox() ~= nil; refresh() end)
        listen(service.TextBoxFocused,function() editing = true; refresh() end)
        listen(service.TextBoxFocusReleased,function() editing = service:GetFocusedTextBox() ~= nil; refresh() end)
        listen(service.GamepadDisconnected,function() if not disposed then slot.reset() end end)
        listen(context.Destroying,lost)
        listen(context.AncestryChanged,function()
            if context.Parent ~= storage then lost() end
        end)
        listen(action.Destroying,lost)
        listen(action.AncestryChanged,function()
            if action.Parent ~= context then lost() end
        end)
        context.Parent = storage
        refresh()
    end
    local ok, err = pcall(function() setup(); return true end)
    if not ok then dispose(); error(err,0) end
    return dispose
end
