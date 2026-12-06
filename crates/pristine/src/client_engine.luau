local function clientBindings(
    service: (string) -> any,
    cameraCustomEnum: () -> any,
    rawByHandle: {[any]: any},
    wrapRaw: (any) -> EngineHandle?,
    isClass: (any, string) -> boolean
)
    local api = {} :: any
    local nativeType: string = "Instance"
    local function is(raw: any, class: string): boolean
        return typeof(raw) == nativeType and isClass(raw, class)
    end
    local function subject(raw: any): any
        return if is(raw, "BasePart") or is(raw, "Humanoid") then raw else nil
    end
    local function workspaceRaw(): any
        return service("Workspace")
    end
    local function localGuiRaw(): any
        local p = service("Players").LocalPlayer
        return if p then p:FindFirstChildOfClass("PlayerGui") else nil
    end
    local function localCharacterRaw(): any
        local p = service("Players").LocalPlayer
        return if p then p.Character else nil
    end
    local function localHumanoidRaw(): any
        local char = localCharacterRaw()
        return if char then char:FindFirstChildOfClass("Humanoid") else nil
    end
    local function localGuiMember(raw: any): boolean
        local gui = localGuiRaw()
        return gui ~= nil and (raw == gui or raw:IsDescendantOf(gui))
    end
    local function isGuiClassName(class: string): boolean
        return class == "GuiObject" or class == "GuiButton" or class == "Frame"
            or class == "ScreenGui" or class == "TextLabel" or class == "TextButton"
            or class == "ImageLabel" or class == "ImageButton" or class == "TextBox"
            or class == "CanvasGroup" or class == "ScrollingFrame"
    end
    local function isWorldClientClass(raw: any): boolean
        return is(raw, "Folder") or is(raw, "Model") or is(raw, "Highlight")
            or is(raw, "ProximityPrompt") or is(raw, "Sound") or is(raw, "AudioPlayer")
            or is(raw, "Attachment") or is(raw, "Light") or is(raw, "ParticleEmitter")
            or subject(raw) ~= nil
    end
    local function node(raw: any): boolean
        if not raw or typeof(raw) ~= nativeType then return false end
        local world = workspaceRaw()
        if raw == world then return true end
        if raw:IsDescendantOf(world) then
            return isWorldClientClass(raw)
        end
        return localGuiMember(raw) and (is(raw, "GuiObject") or is(raw, "LayerCollector") or is(raw, "PlayerGui") or is(raw, "Folder"))
    end
    api.node = node
    api.validFor = function(raw: any, class: string): boolean
        if typeof(raw) ~= nativeType then return false end
        if class == "CameraSubject" then
            return subject(raw) ~= nil and raw:IsDescendantOf(workspaceRaw())
        end
        if class == "Camera" then
            local world = workspaceRaw()
            return is(raw, "Camera") and (raw == world.CurrentCamera or raw:IsDescendantOf(world))
        end
        if isGuiClassName(class) then
            return is(raw, class) and localGuiMember(raw)
        end
        if class == "Instance" then
            return node(raw)
        end
        if class == "Model" or class == "BasePart" or class == "Part" or class == "MeshPart"
            or class == "Humanoid" or class == "Highlight" or class == "ProximityPrompt"
            or class == "Sound" or class == "Folder" or class == "AudioPlayer"
            or class == "Attachment" or class == "PointLight" or class == "SpotLight"
            or class == "SurfaceLight" or class == "ParticleEmitter"
        then
            return is(raw, class) and (raw:IsDescendantOf(workspaceRaw()) or localGuiMember(raw))
        end
        return false
    end
    api.canWrap = function(raw: any): boolean
        if typeof(raw) ~= nativeType then return false end
        if node(raw) then return true end
        local world = workspaceRaw()
        if is(raw, "Camera") and (raw == world.CurrentCamera or raw:IsDescendantOf(world)) then
            return true
        end
        return false
    end
    local function checkedRaw(h: EngineHandle, class: string): any
        local raw = rawByHandle[h]
        assert(raw ~= nil and api.validFor(raw, class), "detached or invalid client handle")
        return raw
    end
    api.child = function(parentRaw: any, name: string): any
        if not node(parentRaw) then return nil end
        local found: any = nil
        for _, item in parentRaw:GetChildren() do
            if item.Name == name then
                if found then return nil end
                found = item
            end
        end
        return if node(found) then found else nil
    end
    api.workspace = function(): EngineHandle
        return assert(wrapRaw(workspaceRaw()))
    end
    api.localGui = function(): EngineHandle?
        return wrapRaw(localGuiRaw())
    end
    api.localUserId = function(): number?
        local p = service("Players").LocalPlayer
        if p == nil then return nil end
        local id = p.UserId
        assert(type(id) == "number" and math.abs(id) <= 9007199254740991 and id == math.floor(id), "invalid LocalPlayer.UserId")
        return id
    end
    api.localCharacter = function(): EngineHandle?
        local c = localCharacterRaw()
        return if c and is(c, "Model") then wrapRaw(c) else nil
    end
    api.localHumanoid = function(): EngineHandle?
        return wrapRaw(localHumanoidRaw())
    end
    api.currentCamera = function(): EngineHandle?
        return wrapRaw(workspaceRaw().CurrentCamera)
    end
    api.cameraSubject = function(cam: EngineHandle): EngineHandle?
        local raw = checkedRaw(cam, "Camera")
        return wrapRaw(subject(raw.CameraSubject))
    end
    api.partSubject = function(part: EngineHandle): EngineHandle
        local raw = checkedRaw(part, "BasePart")
        return assert(wrapRaw(raw))
    end
    api.humanoidSubject = function(h: EngineHandle): EngineHandle
        local raw = checkedRaw(h, "Humanoid")
        return assert(wrapRaw(raw))
    end
    api.setCameraSubject = function(cam: EngineHandle, subj: EngineHandle): true
        local world = workspaceRaw()
        local camRaw = checkedRaw(cam, "Camera")
        local subjRaw = checkedRaw(subj, "CameraSubject")
        assert(camRaw:IsDescendantOf(world) and subjRaw:IsDescendantOf(world), "detached camera or subject")
        camRaw.CameraSubject = subjRaw
        return true
    end
    local function listen(signal: any, invoke: any): () -> ()
        local c = signal:Connect(invoke)
        return function() c:Disconnect() end
    end
    local function connectSub(install: (any) -> () -> (), handler: any): any
        return task_state.connection(task_state.subscribe(install, handler, nil))
    end
    local function cameraChangedInstaller(): any
        local changed = workspaceRaw():GetPropertyChangedSignal("CurrentCamera")
        return function(invoke: any) return listen(changed, function() invoke() end) end
    end
    api.onCameraChanged = function(handler: any): any
        return connectSub(cameraChangedInstaller(), handler)
    end
    api.onActivated = function(gui: EngineHandle, handler: any): any
        local raw = checkedRaw(gui, "GuiButton")
        return connectSub(function(invoke: any)
            return listen(raw.Activated, function() if localGuiMember(raw) then invoke() end end)
        end, handler)
    end
    api.onMouseEnter = function(gui: EngineHandle, handler: any): any
        local raw = checkedRaw(gui, "GuiObject")
        return connectSub(function(invoke: any)
            return listen(raw.MouseEnter, function() if localGuiMember(raw) then invoke() end end)
        end, handler)
    end
    api.onMouseLeave = function(gui: EngineHandle, handler: any): any
        local raw = checkedRaw(gui, "GuiObject")
        return connectSub(function(invoke: any)
            return listen(raw.MouseLeave, function() if localGuiMember(raw) then invoke() end end)
        end, handler)
    end
    api.onMouseButton1Down = function(gui: EngineHandle, handler: any): any
        local raw = checkedRaw(gui, "GuiButton")
        return connectSub(function(invoke: any)
            return listen(raw.MouseButton1Down, function() if localGuiMember(raw) then invoke() end end)
        end, handler)
    end
    api.onMouseButton1Up = function(gui: EngineHandle, handler: any): any
        local raw = checkedRaw(gui, "GuiButton")
        return connectSub(function(invoke: any)
            return listen(raw.MouseButton1Up, function() if localGuiMember(raw) then invoke() end end)
        end, handler)
    end
    api.onTextChanged = function(box: EngineHandle, handler: any): any
        local raw = checkedRaw(box, "TextBox")
        local signal = raw:GetPropertyChangedSignal("Text")
        return connectSub(function(invoke: any)
            return listen(signal, function() if localGuiMember(raw) then invoke(raw.Text) end end)
        end, handler)
    end
    api.onFocusLost = function(box: EngineHandle, handler: any): any
        local raw = checkedRaw(box, "TextBox")
        return connectSub(function(invoke: any)
            return listen(raw.FocusLost, function(enterPressed: boolean) if localGuiMember(raw) then invoke(enterPressed == true) end end)
        end, handler)
    end
    api.onChildrenChanged = function(parent: EngineHandle, handler: any): any
        local raw = checkedRaw(parent, "Instance")
        return connectSub(function(invoke: any)
            local function changed() if node(raw) then invoke() end end
            local added = listen(raw.ChildAdded, changed)
            local ok, removed = pcall(listen, raw.ChildRemoved, changed)
            if not ok then added(); error(removed, 0) end
            return function() added(); removed() end
        end, handler)
    end
    api.onInputBegan = function(handler: any): any
        local signal = service("UserInputService").InputBegan
        return connectSub(function(invoke: any)
            return listen(signal, function(input: any, processed: boolean)
                invoke(input.UserInputType.Name, input.KeyCode.Name, processed)
            end)
        end, handler)
    end
    api.onInputEnded = function(handler: any): any
        local signal = service("UserInputService").InputEnded
        return connectSub(function(invoke: any)
            return listen(signal, function(input: any, processed: boolean)
                invoke(input.UserInputType.Name, input.KeyCode.Name, processed)
            end)
        end, handler)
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
                local camera = workspaceRaw().CurrentCamera
                if baseline and (not active or baseline.camera ~= camera) then
                    local saved = baseline
                    baseline = nil
                    if saved.camera.Parent then
                        local previous = saved.subject
                        if not previous or not previous:IsDescendantOf(workspaceRaw()) then previous = localHumanoidRaw() end
                        if previous then saved.camera.CameraSubject = previous end
                        saved.camera.CameraType = saved.kind
                    end
                end
                if active and camera and camera == workspaceRaw().CurrentCamera and active == follows[#follows] then
                    if not baseline then baseline = {camera=camera, subject=camera.CameraSubject, kind=camera.CameraType} end
                    camera.CameraType = cameraCustomEnum()
                    if camera == workspaceRaw().CurrentCamera and active == follows[#follows] and active.subject:IsDescendantOf(workspaceRaw()) then
                        camera.CameraSubject = active.subject
                    end
                end
            end
        end)
        updating = false
        if not ok then error(fault, 0) end
    end
    api.followCameraSubject = function(subj: EngineHandle): any
        local value = checkedRaw(subj, "CameraSubject")
        assert(value:IsDescendantOf(workspaceRaw()), "detached camera subject")
        if not disconnect then disconnect = cameraChangedInstaller()(refresh) end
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
        return task_state.connection(close)
    end
    return table.freeze(api)
end
