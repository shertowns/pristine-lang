local client_api: any = (function()
    local api = {} :: any
    local rawByHandle: {[any]: any} = setmetatable({}, {__mode="k"}) :: any
    local handles: {[number]: {[any]: any}} = {}
    function api.pack(raw: any, id: number, sealValue: any): any
        if raw == nil then return nil end
        local cache = handles[id]
        if not cache then
            cache = setmetatable({}, {__mode="kv"}) :: any
            handles[id] = cache
        end
        local handle = cache[raw]
        if not handle then
            handle = sealValue(id, {identity=newproxy(false)})
            cache[raw], rawByHandle[handle] = handle, raw
        end
        return handle
    end
    function api.raw(handle: any, id: number, brands: any): any
        assert(brands[handle] == id and rawByHandle[handle], "invalid client handle")
        return rawByHandle[handle]
    end
    local function service(name: string): any
        local env: any = getfenv()
        local game = env.game
        assert(game and game:GetService("RunService"):IsClient(), "client binding requires the Roblox client")
        return game:GetService(name)
    end
    local function is(raw: any, class: string): boolean
        local nativeType: string = "Instance"
        return typeof(raw) == nativeType and raw:IsA(class)
    end
    local function subject(raw: any): any
        return if is(raw, "BasePart") or is(raw, "Humanoid") then raw else nil
    end
    function api.workspaceRoot(): any return service("Workspace") end
    function api.localGui(): any
        local p = service("Players").LocalPlayer
        return if p then p:FindFirstChildOfClass("PlayerGui") else nil
    end
    function api.localCharacter(): any
        local p = service("Players").LocalPlayer
        return if p then p.Character else nil
    end
    function api.localHumanoid(): any
        local char = api.localCharacter()
        return if char then char:FindFirstChildOfClass("Humanoid") else nil
    end
    local function localGuiMember(raw: any): boolean
        local gui = api.localGui()
        return gui ~= nil and (raw == gui or raw:IsDescendantOf(gui))
    end
    local function node(raw: any): boolean
        if not raw then return false end
        local world = api.workspaceRoot()
        if raw == world then return true end
        if raw:IsDescendantOf(world) then
            return is(raw,"Folder") or is(raw,"Model") or subject(raw) ~= nil
        end
        return localGuiMember(raw) and (is(raw,"GuiObject") or is(raw,"LayerCollector") or is(raw,"PlayerGui") or is(raw,"Folder"))
    end
    function api.child(parent: any, name: string): any
        if not node(parent) then return nil end
        local found: any = nil
        for _, item in parent:GetChildren() do
            if item.Name == name then
                if found then return nil end
                found = item
            end
        end
        return if node(found) then found else nil
    end
    function api.asPart(raw: any): any return if is(raw,"BasePart") then raw else nil end
    function api.asHumanoid(raw: any): any return if is(raw,"Humanoid") then raw else nil end
    function api.asGui(raw: any): any return if is(raw,"GuiObject") and localGuiMember(raw) then raw else nil end
    function api.asButton(raw: any): any return if is(raw,"GuiButton") and localGuiMember(raw) then raw else nil end
    function api.asTextLabel(raw: any): any return if is(raw,"TextLabel") and localGuiMember(raw) then raw else nil end
    function api.asTextButton(raw: any): any return if is(raw,"TextButton") and localGuiMember(raw) then raw else nil end
    function api.import(class: string, value: any): any
        -- Existing LocalScripts may pass a genuine engine instance across this boundary.
        -- Pristine receives the same sealed handle as a checked lookup in this module.
        local nativeType: string = "Instance"
        if typeof(value) ~= nativeType then return nil end
        local world = api.workspaceRoot()
        if class == "ClientNode" then return if node(value) then value else nil end
        if class == "GuiObject" then return api.asGui(value) end
        if class == "GuiButton" then return api.asButton(value) end
        if class == "TextLabel" then return api.asTextLabel(value) end
        if class == "TextButton" then return api.asTextButton(value) end
        if class == "Camera" then return if is(value,"Camera") and value == world.CurrentCamera then value else nil end
        if not value:IsDescendantOf(world) then return nil end
        if class == "CameraSubject" then return subject(value) end
        if class == "Humanoid" or class == "BasePart" then return if is(value,class) then value else nil end
        return nil
    end
    function api.currentCamera(): any return api.workspaceRoot().CurrentCamera end
    function api.cameraSubject(camera: any): any return subject(camera.CameraSubject) end
    local function finiteNumber(value: any, label: string): number
        assert(type(value) == "number" and value > -math.huge and value < math.huge, "nonfinite " .. label)
        return value
    end
    local function checkScope(raw: any, scope: string)
        if scope == "gui" then
            assert(localGuiMember(raw), "detached GUI")
        elseif scope == "workspace" then
            assert(raw:IsDescendantOf(api.workspaceRoot()), "detached client instance")
        elseif scope == "camera" then
            local world = api.workspaceRoot()
            assert(is(raw, "Camera") and (raw == world.CurrentCamera or raw:IsDescendantOf(world)), "detached camera")
        else
            assert(node(raw), "detached client node")
        end
    end
    function api.readProp(raw: any, scope: string, name: string, kind: string, isEnum: boolean, spatial: any): any
        checkScope(raw, scope)
        local value: any = raw[name]
        if kind == "bool" then
            assert(type(value) == "boolean", "expected boolean " .. name)
            return value
        elseif kind == "number" then
            return finiteNumber(value, name)
        elseif kind == "int" then
            local n = finiteNumber(value, name)
            assert(n == math.floor(n) and math.abs(n) <= 9007199254740991, "out-of-range integer " .. name)
            return n
        elseif kind == "string" then
            assert(type(value) == "string" and utf8.len(value) ~= nil, "invalid UTF-8 " .. name)
            return value
        elseif isEnum then
            local enumType: string = "EnumItem"
            assert(typeof(value) == enumType and type(value.Value) == "number", "expected EnumItem " .. name)
            return spatial.literal(kind, {value.Value})
        elseif kind == "Color3" then
            local colorType: string = "Color3"
            assert(typeof(value) == colorType, "expected Color3 " .. name)
            return spatial.rgb(
                math.clamp(math.round(value.R * 255), 0, 255),
                math.clamp(math.round(value.G * 255), 0, 255),
                math.clamp(math.round(value.B * 255), 0, 255)
            )
        elseif kind == "Vector2" then
            local v2Type: string = "Vector2"
            assert(typeof(value) == v2Type, "expected Vector2 " .. name)
            return spatial.vector2(value.X, value.Y)
        elseif kind == "Vector3" then
            return assert(spatial.fromVector3(value), "expected Vector3 " .. name)
        elseif kind == "CFrame" then
            return assert(spatial.fromCFrame(value), "expected CFrame " .. name)
        elseif kind == "UDim" then
            local uType: string = "UDim"
            assert(typeof(value) == uType, "expected UDim " .. name)
            return spatial.udim(value.Scale, math.round(value.Offset))
        elseif kind == "UDim2" then
            local u2Type: string = "UDim2"
            assert(typeof(value) == u2Type, "expected UDim2 " .. name)
            return spatial.udim2(value.X.Scale, math.round(value.X.Offset), value.Y.Scale, math.round(value.Y.Offset))
        elseif kind == "Font" then
            local fType: string = "Font"
            assert(typeof(value) == fType and type(value.Family) == "string" and utf8.len(value.Family) ~= nil, "expected Font " .. name)
            return spatial.font(
                value.Family,
                spatial.literal("FontWeight", {value.Weight.Value}),
                spatial.literal("FontStyle", {value.Style.Value})
            )
        end
        error("unsupported property type " .. kind, 0)
    end
    function api.writeProp(raw: any, scope: string, name: string, kind: string, isEnum: boolean, value: any, spatial: any): true
        checkScope(raw, scope)
        local out: any = value
        if isEnum then
            out = assert(spatial.toEnum(kind, value), "invalid EnumItem for " .. name)
        elseif kind == "Color3" then
            out = spatial.toColor3(value)
        elseif kind == "Vector2" then
            out = spatial.toVector2(value)
        elseif kind == "Vector3" then
            out = spatial.toVector3(value)
        elseif kind == "CFrame" then
            out = spatial.toCFrame(value)
        elseif kind == "UDim" then
            out = spatial.toUDim(value)
        elseif kind == "UDim2" then
            out = spatial.toUDim2(value)
        elseif kind == "Font" then
            out = assert(spatial.toFont(value), "invalid Font for " .. name)
        end
        raw[name] = out
        return true
    end
    api.partSubject = subject
    api.humanoidSubject = subject
    function api.setCameraSubject(camera: any, value: any): true
        local world = api.workspaceRoot()
        assert(camera:IsDescendantOf(world) and value:IsDescendantOf(world), "detached camera or subject")
        camera.CameraSubject = value
        return true
    end
    function api.guiVisible(gui: any): boolean return assert(api.asGui(gui), "detached GUI").Visible end
    function api.setGuiVisible(gui: any, visible: boolean): true
        assert(api.asGui(gui), "detached GUI").Visible = visible
        return true
    end
    local function listen(signal: any, invoke: any): () -> ()
        local c = signal:Connect(invoke)
        return function() c:Disconnect() end
    end
    function api.onCameraChanged(): any
        local changed = api.workspaceRoot():GetPropertyChangedSignal("CurrentCamera")
        return function(invoke: any) return listen(changed, function() invoke() end) end
    end
    function api.onActivated(gui: any): any
        assert(is(gui,"GuiButton") and localGuiMember(gui), "expected a local GuiButton")
        return function(invoke: any)
            return listen(gui.Activated, function() if localGuiMember(gui) then invoke() end end)
        end
    end
    function api.onMouseEnter(gui: any): any
        assert(is(gui,"GuiObject") and localGuiMember(gui), "expected a local GuiObject")
        return function(invoke: any)
            return listen(gui.MouseEnter, function() if localGuiMember(gui) then invoke() end end)
        end
    end
    function api.onMouseLeave(gui: any): any
        assert(is(gui,"GuiObject") and localGuiMember(gui), "expected a local GuiObject")
        return function(invoke: any)
            return listen(gui.MouseLeave, function() if localGuiMember(gui) then invoke() end end)
        end
    end
    function api.onMouseButton1Down(gui: any): any
        assert(is(gui,"GuiButton") and localGuiMember(gui), "expected a local GuiButton")
        return function(invoke: any)
            return listen(gui.MouseButton1Down, function() if localGuiMember(gui) then invoke() end end)
        end
    end
    function api.onMouseButton1Up(gui: any): any
        assert(is(gui,"GuiButton") and localGuiMember(gui), "expected a local GuiButton")
        return function(invoke: any)
            return listen(gui.MouseButton1Up, function() if localGuiMember(gui) then invoke() end end)
        end
    end
    function api.onChildrenChanged(parent: any): any
        assert(node(parent), "detached parent")
        return function(invoke: any)
            local function changed() if node(parent) then invoke() end end
            local added = listen(parent.ChildAdded, changed)
            local ok, removed = pcall(listen, parent.ChildRemoved, changed)
            if not ok then added(); error(removed, 0) end
            return function() added(); removed() end
        end
    end
    function api.onInputBegan(): any
        local signal = service("UserInputService").InputBegan
        return function(invoke: any)
            return listen(signal, function(input: any, processed: boolean)
                invoke(input.UserInputType.Name, input.KeyCode.Name, processed)
            end)
        end
    end
    function api.onInputEnded(): any
        local signal = service("UserInputService").InputEnded
        return function(invoke: any)
            return listen(signal, function(input: any, processed: boolean)
                invoke(input.UserInputType.Name, input.KeyCode.Name, processed)
            end)
        end
    end

    local follows: {any} = {}
    local baseline: any = nil
    local disconnect: (() -> ())? = nil
    local updating = false
    local dirty = false
    local function refresh()
        dirty = true
        if updating then return end
        updating = true
        local ok, fault = pcall(function()
            while dirty do
                dirty = false
                local active = follows[#follows]
                local camera = api.currentCamera()
                if baseline and (not active or baseline.camera ~= camera) then
                    local saved = baseline
                    baseline = nil
                    if saved.camera.Parent then
                        local previous = saved.subject
                        if not previous or not previous:IsDescendantOf(api.workspaceRoot()) then previous = api.localHumanoid() end
                        if previous then saved.camera.CameraSubject = previous end
                        saved.camera.CameraType = saved.kind
                    end
                end
                if active and camera and camera == api.currentCamera() and active == follows[#follows] then
                    if not baseline then baseline = {camera=camera, subject=camera.CameraSubject, kind=camera.CameraType} end
                    local env: any = getfenv()
                    camera.CameraType = env.Enum.CameraType.Custom
                    if camera == api.currentCamera() and active == follows[#follows] and active.subject:IsDescendantOf(api.workspaceRoot()) then
                        camera.CameraSubject = active.subject
                    end
                end
            end
        end)
        updating = false
        if not ok then error(fault, 0) end
    end
    function api.followCameraSubject(value: any): () -> ()
        assert(value:IsDescendantOf(api.workspaceRoot()), "detached camera subject")
        if not disconnect then disconnect = api.onCameraChanged()(refresh) end
        local session = {subject=value}
        table.insert(follows, session)
        local function close()
            local at = table.find(follows, session)
            if not at then return end
            table.remove(follows, at)
            if #follows == 0 and disconnect then disconnect(); disconnect = nil end
            refresh()
        end
        local ok, fault = pcall(function() refresh(); return true end)
        if not ok then close(); error(fault, 0) end
        return close
    end
    return table.freeze(api)
end)()
