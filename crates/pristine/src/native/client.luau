local client_api: any = (function(hostEnv: () -> any)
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
        local env: any = hostEnv()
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
            return is(raw,"Folder") or is(raw,"Model") or is(raw,"Highlight") or is(raw,"ProximityPrompt") or is(raw,"Sound") or subject(raw) ~= nil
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
    function api.asImageLabel(raw: any): any return if is(raw,"ImageLabel") and localGuiMember(raw) then raw else nil end
    function api.asImageButton(raw: any): any return if is(raw,"ImageButton") and localGuiMember(raw) then raw else nil end
    function api.asTextBox(raw: any): any return if is(raw,"TextBox") and localGuiMember(raw) then raw else nil end
    function api.asCanvasGroup(raw: any): any return if is(raw,"CanvasGroup") and localGuiMember(raw) then raw else nil end
    function api.asScrollingFrame(raw: any): any return if is(raw,"ScrollingFrame") and localGuiMember(raw) then raw else nil end
    function api.asHighlight(raw: any): any return if is(raw,"Highlight") then raw else nil end
    function api.asProximityPrompt(raw: any): any return if is(raw,"ProximityPrompt") then raw else nil end
    function api.asSound(raw: any): any return if is(raw,"Sound") then raw else nil end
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
        if class == "ImageLabel" then return api.asImageLabel(value) end
        if class == "ImageButton" then return api.asImageButton(value) end
        if class == "TextBox" then return api.asTextBox(value) end
        if class == "CanvasGroup" then return api.asCanvasGroup(value) end
        if class == "ScrollingFrame" then return api.asScrollingFrame(value) end
        if class == "Camera" then return if is(value,"Camera") and value == world.CurrentCamera then value else nil end
        if not value:IsDescendantOf(world) then return nil end
        if class == "CameraSubject" then return subject(value) end
        if class == "Humanoid" or class == "BasePart" or class == "Highlight" or class == "ProximityPrompt" or class == "Sound" then return if is(value,class) then value else nil end
        return nil
    end
    function api.currentCamera(): any return api.workspaceRoot().CurrentCamera end
    function api.cameraSubject(camera: any): any return subject(camera.CameraSubject) end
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
    function api.checkedRaw(handle: any, id: number, scope: string, brands: any): any
        local raw = api.raw(handle, id, brands)
        checkScope(raw, scope)
        return raw
    end
    api.partSubject = subject
    api.humanoidSubject = subject
    function api.setCameraSubject(camera: any, value: any): true
        local world = api.workspaceRoot()
        assert(camera:IsDescendantOf(world) and value:IsDescendantOf(world), "detached camera or subject")
        camera.CameraSubject = value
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
    function api.onTextChanged(box: any): any
        assert(is(box,"TextBox") and localGuiMember(box), "expected a local TextBox")
        local signal = box:GetPropertyChangedSignal("Text")
        return function(invoke: any)
            return listen(signal, function() if localGuiMember(box) then invoke(box.Text) end end)
        end
    end
    function api.onFocusLost(box: any): any
        assert(is(box,"TextBox") and localGuiMember(box), "expected a local TextBox")
        return function(invoke: any)
            return listen(box.FocusLost, function(enterPressed: boolean) if localGuiMember(box) then invoke(enterPressed == true) end end)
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
                    local env: any = hostEnv()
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
end)(clientHostEnv)
