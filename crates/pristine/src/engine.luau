local rawByHandle: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
local handleByRaw: {[any]: any} = setmetatable({}, {__mode = "kv"}) :: any
local owners: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any

local counts = { acquired = 0, released = 0, transferred = 0 }

local nativeType: string = "Instance"
local function ordinary(raw: any): boolean
    return typeof(raw) == nativeType and grants[raw.ClassName] ~= nil
end

local clientApi: any = nil

local function wrap(raw: any): EngineHandle?
    if typeof(raw) ~= nativeType then return nil end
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

local function isClass(raw: any, class: string): boolean
    if raw.ClassName == class then return true end
    if type(raw.IsA) == "function" then return raw:IsA(class) == true end
    if class == "BasePart" then return raw.ClassName == "Part" or raw.ClassName == "MeshPart" end
    return false
end

local function valid(handle: any, class: string): boolean
    local raw = rawByHandle[handle]
    if raw == nil or owners[handle] then return false end
    if class == "Player" then return typeof(raw) == nativeType and raw.ClassName == "Player" end
    if clientApi ~= nil then
        return clientApi.validFor(raw, class)
    end
    if class == "Model" then return typeof(raw) == nativeType and raw.ClassName == "Model" end
    return ordinary(raw) and (class == "Instance" or isClass(raw, class))
end

local function access(handle: any, class: string, grant: string): any
    assert(valid(handle, class), "invalid or protected engine receiver")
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

return table.freeze({
    gameplaySeed = function(): number
        -- Roblox seeds Random.new() from its internal entropy source when called with no arguments.
        local rng = assert(randomHost(), "gameplaySeed requires the Roblox Random host").new()
        local seed = rng:NextInteger(1,2147483646)
        assert(type(seed) == "number" and seed >= 1 and seed <= 2147483646 and seed % 1 == 0, "invalid gameplay seed from host")
        return seed
    end,
    -- @analytics-methods
    clock = function(): number
        local t = os.clock()
        assert(type(t) == "number" and math.abs(t) < math.huge, "R0001: nonfinite clock")
        return t
    end,
    serverTime = function(): number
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
    findChild = function(h: EngineHandle, name: string): EngineHandle?
        local raw = anyInstanceRaw(h)
        local want = text(name)
        local child = if clientApi ~= nil then clientApi.child(raw, want)
            elseif type(raw.FindFirstChild) == "function" then raw:FindFirstChild(want)
            else nil
        return if child ~= nil then wrap(child) else nil
    end,
    findChildPath = function(h: EngineHandle, path: {string}): EngineHandle?
        anyInstanceRaw(h)
        local cur: EngineHandle? = h
        for _, segment in ipairs(path) do
            if cur == nil then return nil end
            local raw = anyInstanceRaw(cur)
            local want = text(segment)
            local child = if clientApi ~= nil then clientApi.child(raw, want)
                elseif type(raw.FindFirstChild) == "function" then raw:FindFirstChild(want)
                else nil
            cur = if child ~= nil then wrap(child) else nil
        end
        return cur
    end,
    parent = function(h: EngineHandle): EngineHandle?
        local p = anyInstanceRaw(h).Parent
        if p == nil then return nil end
        return wrap(p)
    end,
    getChildren = function(h: EngineHandle): {EngineHandle}
        local raw = anyInstanceRaw(h)
        local out: {EngineHandle} = {}
        for _, child in raw:GetChildren() do
            local wrapped = wrap(child)
            if wrapped ~= nil then table.insert(out, wrapped) end
        end
        return table.freeze(out)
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
        created.Parent = parentRaw
        local wrapped = wrap(created)
        if wrapped == nil then
            created:Destroy()
            return nil
        end
        return wrapped
    end,
    destroy = function(h: EngineHandle): true
        local raw = access(h, "Instance", "callDestroy")
        raw:Destroy()
        return true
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
        local out: {EngineHandle} = {}
        for _, raw in engineService("CollectionService"):GetTagged(text(tag)) do
            local h = wrap(raw)
            if h ~= nil then table.insert(out, h) end
        end
        return table.freeze(out)
    end,
    tweenNumber = function(h: EngineHandle, prop: string, val: number, dur: number, style: any, dir: any): true
        assert(type(val) == "number" and math.abs(val) < math.huge, "R0001: nonfinite tween value")
        return playTween(h, prop, val, dur, style, dir)
    end,
    tweenColor = function(h: EngineHandle, prop: string, val: any, dur: number, style: any, dir: any): true
        return playTween(h, prop, assert(spatialApi and spatialApi.toColor3(val), "invalid Color3"), dur, style, dir)
    end,
    tweenVector3 = function(h: EngineHandle, prop: string, val: any, dur: number, style: any, dir: any): true
        return playTween(h, prop, assert(spatialApi and spatialApi.toVector3(val), "invalid Vector3"), dur, style, dir)
    end,
    tweenCFrame = function(h: EngineHandle, prop: string, val: any, dur: number, style: any, dir: any): true
        return playTween(h, prop, assert(spatialApi and spatialApi.toCFrame(val), "invalid CFrame"), dur, style, dir)
    end,
    tweenUDim2 = function(h: EngineHandle, prop: string, val: any, dur: number, style: any, dir: any): true
        return playTween(h, prop, assert(spatialApi and spatialApi.toUDim2(val), "invalid UDim2"), dur, style, dir)
    end,
    onTouched = function(owner: any, part: EngineHandle, handler: (EngineHandle) -> any): true
        local raw = anyInstanceRaw(part)
        assert(raw:IsA("BasePart"), "onTouched requires a BasePart instance")
        local disconnect = task_state.subscribe(function(invoke: any)
            local c = raw.Touched:Connect(function(other: any)
                local wrapped = wrap(other)
                if wrapped ~= nil then invoke(wrapped) end
            end)
            return function() c:Disconnect() end
        end, handler, nil)
        owner.own(disconnect)
        return true
    end,
    onPromptTriggered = function(owner: any, prompt: EngineHandle, handler: (EngineHandle) -> any): true
        local raw = anyInstanceRaw(prompt)
        assert(raw:IsA("ProximityPrompt"), "onPromptTriggered requires a ProximityPrompt instance")
        local disconnect = task_state.subscribe(function(invoke: any)
            local c = raw.Triggered:Connect(function(player: any)
                local wrapped = wrap(player)
                if wrapped ~= nil then invoke(wrapped) end
            end)
            return function() c:Disconnect() end
        end, handler, nil)
        owner.own(disconnect)
        return true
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
            local store = engineService("DataStoreService"):GetDataStore(text(storeName))
            local got = store:GetAsync(text(key))
            if got == nil then return nil end
            return text(got)
        end)
        return wrapResult(ok, value, resId, sealValue)
    end,
    datastoreSet = function(storeName: string, key: string, value: string, resId: number, sealValue: any): any
        local ok, err = pcall(function()
            local store = engineService("DataStoreService"):GetDataStore(text(storeName))
            store:SetAsync(text(key), text(value))
            return true
        end)
        return wrapResult(ok, err, resId, sealValue)
    end,
    datastoreRemove = function(storeName: string, key: string, resId: number, sealValue: any): any
        local ok, err = pcall(function()
            local store = engineService("DataStoreService"):GetDataStore(text(storeName))
            store:RemoveAsync(text(key))
            return true
        end)
        return wrapResult(ok, err, resId, sealValue)
    end,
    datastoreUpdate = function(storeName: string, key: string, transform: (string?) -> string?, resId: number, sealValue: any): any
        local ok, value = pcall(function(): string?
            local store = engineService("DataStoreService"):GetDataStore(text(storeName))
            local got = store:UpdateAsync(text(key), function(old: any): string?
                local current: string? = if old == nil then nil else text(old)
                local nextVal = transform(current)
                if nextVal == nil then return nil end
                return text(nextVal)
            end)
            if got == nil then return nil end
            return text(got)
        end)
        return wrapResult(ok, value, resId, sealValue)
    end,
    playSound = function(h: EngineHandle): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Sound") or isClass(raw, "AudioPlayer"), "playSound requires a Sound or AudioPlayer")
        if linkedRuntime then
            raw:Play()
        elseif not pcall(function() raw:Play() end) then
            if isClass(raw, "Sound") then raw.Playing = true end
        end
        return true
    end,
    stopSound = function(h: EngineHandle): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Sound") or isClass(raw, "AudioPlayer"), "stopSound requires a Sound or AudioPlayer")
        if linkedRuntime then
            raw:Stop()
        elseif not pcall(function() raw:Stop() end) then
            if isClass(raw, "Sound") then raw.Playing = false end
        end
        return true
    end,
    emitParticles = function(h: EngineHandle, count: number): true
        assert(type(count) == "number" and count >= 0 and count == math.floor(count), "emitParticles count must be a non-negative integer")
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "ParticleEmitter"), "emitParticles requires a ParticleEmitter")
        if linkedRuntime then
            raw:Emit(count)
        else
            pcall(function() raw:Emit(count) end)
        end
        return true
    end,
    takeDamage = function(h: EngineHandle, amount: number): true
        assert(type(amount) == "number" and amount >= 0 and amount < math.huge, "takeDamage amount must be finite and non-negative")
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Humanoid"), "takeDamage requires a Humanoid")
        if linkedRuntime then
            raw:TakeDamage(amount)
        elseif not pcall(function() raw:TakeDamage(amount) end) then
            raw.Health = math.max(0, raw.Health - amount)
        end
        return true
    end,
    moveTo = function(h: EngineHandle, target: any): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "Humanoid"), "moveTo requires a Humanoid")
        local nativeVec = assert(spatialApi and spatialApi.toVector3(target), "invalid Vector3")
        if linkedRuntime then
            raw:MoveTo(nativeVec)
        else
            pcall(function() raw:MoveTo(nativeVec) end)
        end
        return true
    end,
    applyImpulse = function(h: EngineHandle, impulse: any): true
        local raw = anyInstanceRaw(h)
        assert(isClass(raw, "BasePart"), "applyImpulse requires a BasePart")
        local nativeVec = assert(spatialApi and spatialApi.toVector3(impulse), "invalid Vector3")
        if linkedRuntime then
            raw:ApplyImpulse(nativeVec)
        else
            pcall(function() raw:ApplyImpulse(nativeVec) end)
        end
        return true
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
    currentCharacter = players.currentCharacter,
    playerFromCharacter = players.playerFromCharacter,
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
        return handle
    end,
})
