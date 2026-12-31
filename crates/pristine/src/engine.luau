local rawByHandle: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
local handleByRaw: {[any]: any} = setmetatable({}, {__mode = "kv"}) :: any
local owners: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
local createdModels: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
-- A native alias can outlive the wrapper that exposed it. Preserve its
-- destruction policy across both APIs, including an ancestor's cleanup.
local bridged: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
local disposed: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any
local disposing: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any

local counts = { acquired = 0, released = 0, transferred = 0 }

local nativeType: string = "Instance"
local function ordinary(raw: any): boolean
    return typeof(raw) == nativeType and grants[raw.ClassName] ~= nil
end

local clientApi: any = nil

local function wrap(raw: any): EngineHandle?
    if typeof(raw) ~= nativeType or disposed[raw] then return nil end
    local ok = if clientApi ~= nil then
        (raw.ClassName == "Player" or clientApi.canWrap(raw))
    else
        (ordinary(raw) or raw.ClassName == "Player" or raw.ClassName == "Model")
    if not ok then return nil end
    local handle = handleByRaw[raw]
    if not handle then
        handle = newproxy(false)
        rawByHandle[handle] = raw
        handleByRaw[raw] = handle
    end
    return handle
end

type InstanceLookup = {
    read ClassName: string,
    read IsA: ((InstanceLookup, string) -> boolean)?,
    read FindFirstChild: ((InstanceLookup, string) -> InstanceLookup?)?,
}
local function isClass(raw: InstanceLookup, class: string): boolean
    if raw.ClassName == class then return true end
    if type(raw.IsA) == "function" then return raw:IsA(class) == true end
    if class == "BasePart" then return raw.ClassName == "Part" or raw.ClassName == "MeshPart" end
    return false
end

local function valid(handle: any, class: string): boolean
    local raw = rawByHandle[handle]
    if raw == nil or owners[handle] or disposed[raw] then return false end
    if class == "Player" then return typeof(raw) == nativeType and raw.ClassName == "Player" end
    if clientApi ~= nil then
        return clientApi.validFor(raw, class)
    end
    if class == "Model" then return typeof(raw) == nativeType and raw.ClassName == "Model" end
    return ordinary(raw) and (class == "Instance" or isClass(raw, class))
end

local function access(handle: any, class: string, grant: string): any
    assert(valid(handle, class), "E0301: invalid or protected engine receiver")
    local raw = rawByHandle[handle]
    local row = grants[raw.ClassName]
    assert(row ~= nil and row[grant], "unreviewed dynamic access")
    return raw
end

local function text(value: any): string
    assert(type(value) == "string" and utf8.len(value) ~= nil, "invalid engine string")
    return value
end

local function adapterRaw(h: EngineHandle, class: string): any
    assert(valid(h, class), "invalid " .. class .. " handle")
    return rawByHandle[h]
end
local players = playerBindings(playersService, wrap, adapterRaw, text)

local function under(h: EngineHandle, ancestor: EngineHandle): boolean
    local raw = access(h, "Instance", "callIsDescendantOf")
    assert(valid(ancestor, "Instance"), "invalid or protected ancestor")
    local value = raw:IsDescendantOf(rawByHandle[ancestor])
    assert(type(value) == "boolean", "invalid IsDescendantOf result")
    return value
end

local function takeOwner(owner: EngineHandle): any
    assert(owners[owner], "invalid clone owner")
    local raw = rawByHandle[owner]
    rawByHandle[owner] = nil
    owners[owner] = nil
    return raw
end

local function destroy(raw: any)
    counts.released += 1
    raw:Destroy()
end

-- @spatial-init
local function anyInstanceRaw(h: EngineHandle): any
    local raw = rawByHandle[h]
    if disposed[raw] then error("E0301: invalid or protected engine receiver", 3) end
    if clientApi ~= nil then
        assert(raw ~= nil and not owners[h] and clientApi.canWrap(raw), "invalid or protected engine receiver")
        return raw
    end
    assert(typeof(raw) == nativeType and not owners[h] and (ordinary(raw) or raw.ClassName == "Model"), "invalid or protected engine receiver")
    return raw
end

local function wrapResult(ok: boolean, val: any, id: number, sealValue: any): any
    if ok then return sealValue(id, {tag = "Ok", p_0 = val}) end
    return sealValue(id, {tag = "Err", p_0 = tostring(val)})
end

local function playTween(h: EngineHandle, prop: string, nativeVal: any, duration: number, style: any, dir: any): true
    assert(type(duration) == "number" and duration > 0 and duration < math.huge, "tween duration must be finite and positive")
    local raw = anyInstanceRaw(h)
    local nativeStyle = assert(spatialApi and spatialApi.toEnum("EasingStyle", style), "invalid EasingStyle")
    local nativeDir = assert(spatialApi and spatialApi.toEnum("EasingDirection", dir), "invalid EasingDirection")
    local info = engineTweenInfo(duration, nativeStyle, nativeDir)
    local goal: {[string]: any} = {}
    goal[text(prop)] = nativeVal
    engineService("TweenService"):Create(raw, info, goal):Play()
    return true
end

local function findChildOne(h: EngineHandle, name: string): EngineHandle?
    local raw: InstanceLookup = anyInstanceRaw(h)
    local want = text(name)
    local child = if clientApi ~= nil then clientApi.child(raw, want)
        elseif type(raw.FindFirstChild) == "function" then raw:FindFirstChild(want)
        else nil
    return if child ~= nil then wrap(child) else nil
end

local function wrapAll(list: {any}): {EngineHandle}
    local out: {EngineHandle} = {}
    for _, raw in list do
        local h = wrap(raw)
        if h ~= nil and (valid(h, "Instance") or valid(h, "Model")) then table.insert(out, h) end
    end
    return table.freeze(out)
end

local function tweenSpatial(kind: string)
    local key = "to" .. kind
    return function(h: EngineHandle, prop: string, val: any, dur: number, style: any, dir: any): true
        return playTween(h, prop, assert(spatialApi and spatialApi[key](val), "invalid " .. kind), dur, style, dir)
    end
end

local function subscribeWrapped(owner: any, h: EngineHandle, class: string, label: string, signalName: string, handler: (EngineHandle) -> any): true
    local raw = anyInstanceRaw(h)
    assert(raw:IsA(class), label .. " requires a " .. class .. " instance")
    local disconnect = task_state.subscribe(function(invoke: any)
        local c = raw[signalName]:Connect(function(arg: any)
            local wrapped = wrap(arg)
            if wrapped ~= nil then invoke(wrapped) end
        end)
        return function() c:Disconnect() end
    end, handler, nil)
    owner.own(disconnect)
    return true
end

local function callNative(action: () -> (), fallback: (() -> ())?): true
    if linkedRuntime then
        action()
    elseif not pcall(action) and fallback ~= nil then
        fallback()
    end
    return true
end

type StoreKeyInfo = {
    GetUserIds: (StoreKeyInfo) -> {number},
    GetMetadata: (StoreKeyInfo) -> {[string]: any},
}
local function dataStore(storeName: string): any
    return engineService("DataStoreService"):GetDataStore(text(storeName))
end

-- @services
local function checkDestroy(raw: any)
    if bridged[raw] and not createdModels[raw] then
        local row = grants[raw.ClassName]
        assert(row and row.callDestroy, "protected Engine handle")
    end
end
-- Keep weak handle tracking in sync across the native and Engine APIs.
local function destroyTracked(raw: any, childrenOnly: boolean?): true
    if disposing[raw] or disposed[raw] then return true end
    checkDestroy(raw)
    -- Destroy detaches the entire tree. Capture it before any callbacks
    -- run and leave guards belonging to another, nested destroy intact.
    local pending: {any} = {}
    if not childrenOnly then table.insert(pending, raw) end
    for _, child in raw:GetDescendants() do
        checkDestroy(child)
        if not disposing[child] and not disposed[child] then
            table.insert(pending, child)
        end
    end
    -- @before-destroy
    for _, node in pending do disposing[node] = true end
    local ok, err = pcall(function()
        if childrenOnly then raw:ClearAllChildren() else raw:Destroy() end
        return true
    end)
    for _, node in pending do
        disposing[node] = nil
        if ok then disposed[node] = true end
    end
    if not ok then error(err, 0) end
    return true
end

-- @native-services
return table.freeze({
    guid = function(): string
        local id = text(engineService("HttpService"):GenerateGUID(false))
        assert(#id == 36, "invalid GUID from host")
        return id
    end,
    gameplaySeed = function(): number
        -- Roblox seeds Random.new() from its internal entropy source when called with no arguments.
        local rng = assert(randomHost(), "gameplaySeed requires the Roblox Random host").new()
        local seed = rng:NextInteger(1,2147483646)
        assert(type(seed) == "number" and seed >= 1 and seed <= 2147483646 and seed % 1 == 0, "invalid gameplay seed from host")
        return seed
    end,
    -- @analytics-methods
    clock = function(): number
        local t = if linkedRuntime then os.clock() else (task_state :: any).virtualTime or os.clock()
        if type(t) ~= "number" or not (math.abs(t) < math.huge) then error("R0001: nonfinite clock",2) end
        return t
    end,
    serverTime = function(): number
        if not linkedRuntime and (task_state :: any).virtualTime ~= nil then
            local t: number = (task_state :: any).virtualTime
            if not (math.abs(t) < math.huge) then error("R0001: nonfinite clock",2) end
            return t
        end
        if linkedRuntime then
            local t = engineService("Workspace"):GetServerTimeNow()
            assert(type(t) == "number" and math.abs(t) < math.huge, "R0001: nonfinite serverTime")
            return t
        end
        local ws = engineService("Workspace")
        local ok, t = pcall(function() return ws:GetServerTimeNow() end)
        if ok and type(t) == "number" and math.abs(t) < math.huge then return t end
        return os.clock()
    end,
    workspace = function(): EngineHandle
        if clientApi ~= nil then return clientApi.workspace() end
        return assert(wrap(engineService("Workspace")))
    end,
    findChild = findChildOne,
    findChildPath = function(h: EngineHandle, path: {string}): EngineHandle?
        anyInstanceRaw(h)
        local cur: EngineHandle? = h
        for _, segment in ipairs(path) do
            if cur == nil then return nil end
            cur = findChildOne(cur, segment)
        end
        return cur
    end,
    parent = function(h: EngineHandle): EngineHandle?
        local p = anyInstanceRaw(h).Parent
        return if p ~= nil then wrap(p) else nil
    end,
    getChildren = function(h: EngineHandle): {EngineHandle}
        return wrapAll(anyInstanceRaw(h):GetChildren())
    end,
    narrow = function(h: EngineHandle, class: string): EngineHandle?
        return if valid(h, class) then h else nil
    end,
    create = function(className: string, parent: EngineHandle): EngineHandle?
        local cls = text(className)
        local row = grants[cls]
        if not ((row ~= nil and row.writeParent) or cls == "Model") then return nil end
        local parentRaw = anyInstanceRaw(parent)
        local created = engineInstanceNew(cls)
        if cls == "Model" then createdModels[created] = true end
        created.Parent = parentRaw
        local wrapped = wrap(created)
        if wrapped == nil then
            created:Destroy()
            return nil
        end
        return wrapped
    end,
    destroy = function(h: EngineHandle): true
        local raw = rawByHandle[h]
        if raw and (disposing[raw] or disposed[raw]) then return true end
        -- Only expose destruction of Models created through this adapter.
        -- Character models and engine-owned roots remain protected.
        if createdModels[raw] then
            assert(valid(h, "Model"), "invalid model")
        else
            raw = access(h, "Instance", "callDestroy")
        end
        return destroyTracked(raw)
    end,
    getAttrString = function(h: EngineHandle, attr: string): string?
        local v = anyInstanceRaw(h):GetAttribute(text(attr))
        return if type(v) == "string" and utf8.len(v) ~= nil then v else nil
    end,
    getAttrNumber = function(h: EngineHandle, attr: string): number?
        local v = anyInstanceRaw(h):GetAttribute(text(attr))
        return if type(v) == "number" and math.abs(v) < math.huge then v else nil
    end,
    getAttrBool = function(h: EngineHandle, attr: string): boolean?
        local v = anyInstanceRaw(h):GetAttribute(text(attr))
        return if type(v) == "boolean" then v else nil
    end,
    setAttrString = function(h: EngineHandle, attr: string, value: string): true
        anyInstanceRaw(h):SetAttribute(text(attr), text(value))
        return true
    end,
    setAttrNumber = function(h: EngineHandle, attr: string, value: number): true
        assert(type(value) == "number" and math.abs(value) < math.huge, "R0001: nonfinite attribute")
        anyInstanceRaw(h):SetAttribute(text(attr), value)
        return true
    end,
    setAttrBool = function(h: EngineHandle, attr: string, value: boolean): true
        anyInstanceRaw(h):SetAttribute(text(attr), value)
        return true
    end,
    clearAttr = function(h: EngineHandle, attr: string): true
        anyInstanceRaw(h):SetAttribute(text(attr), nil)
        return true
    end,
    hasTag = function(h: EngineHandle, tag: string): boolean
        local raw = rawByHandle[h]
        if raw and (disposed[raw] or (clientApi and not clientApi.canWrap(raw))) then return false end
        return engineService("CollectionService"):HasTag(anyInstanceRaw(h), text(tag)) == true
    end,
    addTag = function(h: EngineHandle, tag: string): true
        engineService("CollectionService"):AddTag(anyInstanceRaw(h), text(tag))
        return true
    end,
    removeTag = function(h: EngineHandle, tag: string): true
        engineService("CollectionService"):RemoveTag(anyInstanceRaw(h), text(tag))
        return true
    end,
    getTagged = function(tag: string): {EngineHandle}
        return wrapAll(engineService("CollectionService"):GetTagged(text(tag)))
    end,
    tweenNumber = function(h: EngineHandle, prop: string, val: number, dur: number, style: any, dir: any): true
        assert(type(val) == "number" and math.abs(val) < math.huge, "R0001: nonfinite tween value")
        return playTween(h, prop, val, dur, style, dir)
    end,
    tweenColor = tweenSpatial("Color3"),
    tweenVector3 = tweenSpatial("Vector3"),
    tweenCFrame = tweenSpatial("CFrame"),
    tweenUDim2 = tweenSpatial("UDim2"),
    onTouched = function(owner: any, part: EngineHandle, handler: (EngineHandle) -> any): true
        return subscribeWrapped(owner, part, "BasePart", "onTouched", "Touched", handler)
    end,
    onPromptTriggered = function(owner: any, prompt: EngineHandle, handler: (EngineHandle) -> any): true
        return subscribeWrapped(owner, prompt, "ProximityPrompt", "onPromptTriggered", "Triggered", handler)
    end,
    httpGet = function(url: string, resId: number, sealValue: any): any
        local ok, body = pcall(function()
            return text(engineService("HttpService"):GetAsync(text(url), false))
        end)
        return wrapResult(ok, body, resId, sealValue)
    end,
    httpPost = function(url: string, data: string, contentType: string, resId: number, sealValue: any): any
        local ok, body = pcall(function()
            local http = engineService("HttpService")
            return text(http:PostAsync(text(url), text(data), httpContentType(text(contentType)), false))
        end)
        return wrapResult(ok, body, resId, sealValue)
    end,
    messagingPublish = function(topic: string, message: string, resId: number, sealValue: any): any
        local ok, err = pcall(function()
            engineService("MessagingService"):PublishAsync(text(topic), text(message))
            return true
        end)
        return wrapResult(ok, err, resId, sealValue)
    end,
    messagingSubscribe = function(owner: any, topic: string, handler: (string) -> any, resId: number, sealValue: any): any
        local ok, err = pcall(function()
            local disconnect = task_state.subscribe(function(invoke: any)
                local conn = engineService("MessagingService"):SubscribeAsync(text(topic), function(packet: any)
                    local data = if type(packet) == "table" then packet.Data else packet
                    if type(data) == "string" and utf8.len(data) ~= nil then
                        invoke(data)
                    end
                end)
                return function() conn:Disconnect() end
            end, handler, nil)
            owner.own(disconnect)
            return true
        end)
        return wrapResult(ok, err, resId, sealValue)
    end,
    datastoreGet = function(storeName: string, key: string, resId: number, sealValue: any): any
        local ok, value = pcall(function(): string?
            local got = dataStore(storeName):GetAsync(text(key))
            return if got == nil then nil else text(got)
        end)
        return wrapResult(ok, value, resId, sealValue)
    end,
    datastoreGetFresh = function(storeName: string, key: string, resId: number, sealValue: any): any
        local ok, value = pcall(function(): string?
            local options = engineInstanceNew("DataStoreGetOptions")
            options.UseCache = false
            local got = dataStore(storeName):GetAsync(text(key), options)
            return if got == nil then nil else text(got)
        end)
        return wrapResult(ok, value, resId, sealValue)
    end,
    datastoreSet = function(storeName: string, key: string, value: string, resId: number, sealValue: any): any
        local ok, err = pcall(function() dataStore(storeName):SetAsync(text(key), text(value)); return true end)
        return wrapResult(ok, err, resId, sealValue)
    end,
    datastoreRemove = function(storeName: string, key: string, resId: number, sealValue: any): any
        local ok, err = pcall(function() dataStore(storeName):RemoveAsync(text(key)); return true end)
        return wrapResult(ok, err, resId, sealValue)
    end,
    datastoreUpdate = function(storeName: string, key: string, userId: number?, transform: (string?) -> string?, resId: number, sealValue: any): any
        if userId ~= nil and userId <= 0 then return wrapResult(false, "invalid user ID", resId, sealValue) end
        local transformFailed = false
        local transformError: any = nil
        local ok, value = pcall(function(): string?
            local got = dataStore(storeName):UpdateAsync(text(key), function(old: any, info: StoreKeyInfo?): (string?, ...any)
                if transformFailed then return nil end
                -- A bad host value is a service error. A failing user transform
                -- must cancel the write and propagate its original panic.
                local completed, nextVal = pcall(transform, if old == nil then nil else text(old))
                if not completed then
                    transformFailed, transformError = true, nextVal
                    return nil
                end
                if nextVal == nil then return nil end
                -- Roblox can retry with a different value and key info. Preserve
                -- the associations from this exact attempt, including tombstones.
                if userId ~= nil then
                    local ids: {number} = if info == nil then {} else table.clone(info:GetUserIds())
                    if not table.find(ids, userId) then table.insert(ids, userId) end
                    if info == nil then return text(nextVal), ids end
                    return text(nextVal), ids, info:GetMetadata()
                end
                if info ~= nil then return text(nextVal), info:GetUserIds(), info:GetMetadata() end
                return text(nextVal)
            end)
            return if got == nil then nil else text(got)
        end)
        if transformFailed then error(transformError, 0) end
        return wrapResult(ok, value, resId, sealValue)
    end,
    playSound = function(h: EngineHandle): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Sound") or isClass(raw, "AudioPlayer"), "playSound requires a Sound or AudioPlayer")
        return callNative(function() raw:Play() end, function() if isClass(raw, "Sound") then raw.Playing = true end end)
    end,
    stopSound = function(h: EngineHandle): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Sound") or isClass(raw, "AudioPlayer"), "stopSound requires a Sound or AudioPlayer")
        return callNative(function() raw:Stop() end, function() if isClass(raw, "Sound") then raw.Playing = false end end)
    end,
    emitParticles = function(h: EngineHandle, count: number): true
        assert(type(count) == "number" and count >= 0 and count == math.floor(count), "emitParticles count must be a non-negative integer")
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "ParticleEmitter"), "emitParticles requires a ParticleEmitter")
        return callNative(function() raw:Emit(count) end, nil)
    end,
    takeDamage = function(h: EngineHandle, amount: number): true
        assert(type(amount) == "number" and amount >= 0 and amount < math.huge, "takeDamage amount must be finite and non-negative")
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Humanoid"), "takeDamage requires a Humanoid")
        return callNative(function() raw:TakeDamage(amount) end, function() raw.Health = math.max(0, raw.Health - amount) end)
    end,
    moveTo = function(h: EngineHandle, target: any): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Humanoid"), "moveTo requires a Humanoid")
        local nativeVec = assert(spatialApi and spatialApi.toVector3(target), "invalid Vector3")
        return callNative(function() raw:MoveTo(nativeVec) end, nil)
    end,
    applyImpulse = function(h: EngineHandle, impulse: any): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "BasePart"), "applyImpulse requires a BasePart")
        local nativeVec = assert(spatialApi and spatialApi.toVector3(impulse), "invalid Vector3")
        return callNative(function() raw:ApplyImpulse(nativeVec) end, nil)
    end,
    userOwnsGamePass = function(userId: number, passId: number, resId: number, sealValue: any): any
        local ok, owns = pcall(function()
            return engineService("MarketplaceService"):UserOwnsGamePassAsync(userId, passId) == true
        end)
        return wrapResult(ok, owns, resId, sealValue)
    end,
    promptProductPurchase = function(player: EngineHandle, productId: number): true
        engineService("MarketplaceService"):PromptProductPurchase(adapterRaw(player, "Player"), productId)
        return true
    end,
    promptGamePassPurchase = function(player: EngineHandle, passId: number): true
        engineService("MarketplaceService"):PromptGamePassPurchase(adapterRaw(player, "Player"), passId)
        return true
    end,
    counts = function() return table.clone(counts) end,
    getPlayers = players.getPlayers,
    playerAdded = players.playerAdded,
    playerRemoving = players.playerRemoving,
    userId = players.userId,
    kick = players.kick,
    underPlayers = players.underPlayers,
    under = under,
    character = players.character,
    currentCharacter = function(player: EngineHandle, model: EngineHandle): boolean
        return not disposed[rawByHandle[model]] and players.currentCharacter(player,model)
    end,
    playerFromCharacter = function(model: EngineHandle): EngineHandle?
        if disposed[rawByHandle[model]] then return nil end
        return players.playerFromCharacter(model)
    end,
    characterAdded = players.characterAdded,
    wrap = wrap, valid = valid,
    propRaw = function(h: EngineHandle, class: string): any
        assert(valid(h, class), "invalid or protected engine receiver")
        return rawByHandle[h]
    end,
    fireClient = function(event: any, player: EngineHandle, frame: buffer)
        event:FireClient(adapterRaw(player, "Player"), frame)
    end,
    asInstance = function(h)
        anyInstanceRaw(h)
        return h
    end,
    waitForChild = function(h, name, timeout)
        local child = task_state.engine(function()
            return waitForChild(access(h, "Instance", "callWaitForChild"), text(name), timeout, ordinary)
        end, function() end) -- borrowed result has no disposition on cancellation
        return wrap(child)
    end,
    clone = function(h)
        local raw = access(h, "Instance", "callClone")
        local copy = raw:Clone()
        if copy == nil then return nil end
        if not ordinary(copy) or copy.ClassName ~= raw.ClassName or copy == raw then return nil end
        local owner = newproxy(false)
        rawByHandle[owner] = copy
        owners[owner] = true
        counts.acquired += 1
        return owner
    end,
    dispose = function(owner: EngineHandle)
        destroy(takeOwner(owner))
        return true
    end,
    guardOwner = function(owner: EngineHandle, body: () -> any): any
        local ok, res = pcall(body)
        if not ok then
            if owners[owner] then destroy(takeOwner(owner)) end
            error(res, 0)
        end
        return res
    end,
    parent_to = function(owner: EngineHandle, parent: EngineHandle): EngineHandle
        local raw = takeOwner(owner)
        local ok, handle = pcall(function(): EngineHandle
            local row = grants[raw.ClassName]
            assert(ordinary(raw) and row ~= nil and row.writeParent, "unreviewed Parent write")
            assert(valid(parent, "Instance"), "invalid or protected engine parent")
            raw.Parent = rawByHandle[parent]
            return assert(wrap(raw))
        end)
        if not ok then
            destroy(raw)
            error(handle, 0)
        end
        counts.transferred += 1
        -- @after-parent
        return handle
    end,
})
