local rawByHandle: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
local handleByRaw: {[any]: any} = setmetatable({}, {__mode = "kv"}) :: any
local owners: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any

local counts = { acquired = 0, released = 0, transferred = 0 }

local nativeType: string = "Instance"
local function ordinary(raw: any): boolean
    return typeof(raw) == nativeType and grants[raw.ClassName] ~= nil
end

local function wrap(raw: any): EngineHandle?
    if not ordinary(raw) and not (typeof(raw) == nativeType and (raw.ClassName == "Player" or raw.ClassName == "Model")) then return nil end
    local handle = handleByRaw[raw]
    if not handle then
        handle = newproxy(false)
        rawByHandle[handle] = raw
        handleByRaw[raw] = handle
    end
    return handle
end

local function valid(handle: any, class: string): boolean
    local raw = rawByHandle[handle]
    if class == "Player" or class == "Model" then return typeof(raw) == nativeType and raw.ClassName == class end
    return ordinary(raw) and not owners[handle] and (class == "Instance" or raw.ClassName == class)
end

local function access(handle: any, class: string, grant: string): any
    assert(valid(handle, class), "invalid or protected engine receiver")
    local raw = rawByHandle[handle]
    assert(grants[raw.ClassName][grant], "unreviewed dynamic access")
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

return table.freeze({
    gameplaySeed = function(): number
        -- Roblox seeds Random.new() from its internal entropy source when called with no arguments.
        local rng = assert(randomHost(), "gameplaySeed requires the Roblox Random host").new()
        local seed = rng:NextInteger(1,2147483646)
        assert(type(seed) == "number" and seed >= 1 and seed <= 2147483646 and seed % 1 == 0, "invalid gameplay seed from host")
        return seed
    end,
    -- @analytics-methods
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
    renameCharacter = players.renameCharacter,
    renameUnder = function(h, ancestor, name): true
        assert(under(h, ancestor), "ancestry changed")
        access(h, "Instance", "writeName").Name = text(name)
        return true
    end,
    wrap = wrap, valid = valid,
    propRaw = function(h: EngineHandle, class: string): any
        assert(valid(h, class), "invalid or protected engine receiver")
        return rawByHandle[h]
    end,
    fireClient = function(event: any, player: EngineHandle, frame: buffer)
        event:FireClient(adapterRaw(player, "Player"), frame)
    end,
    name = function(h) return text(access(h, "Instance", "readName").Name) end,
    className = function(h) return text(access(h, "Instance", "readClassName").ClassName) end,
    isAudioPlayer = function(h) return access(h, "Instance", "readClassName").ClassName == "AudioPlayer" end,
    asInstance = function(h)
        access(h, "Instance", "readClassName")
        return h
    end,
    isPlaying = function(h)
        local value = access(h, "AudioPlayer", "readIsPlaying").IsPlaying
        assert(type(value) == "boolean", "invalid IsPlaying result")
        return value
    end,
    setName = function(h, name): true
        access(h, "Instance", "writeName").Name = text(name)
        return true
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
    parent_to = function(owner: EngineHandle, parent: EngineHandle): EngineHandle
        local raw = takeOwner(owner)
        local ok, handle = pcall(function(): EngineHandle
            assert(ordinary(raw) and grants[raw.ClassName].writeParent, "unreviewed Parent write")
            assert(valid(parent, "Instance"), "invalid or protected engine parent")
            local borrowed = assert(wrap(raw))
            raw.Parent = rawByHandle[parent]
            return borrowed
        end)
        if not ok then
            destroy(raw)
            error(handle, 0)
        end
        counts.transferred += 1
        return handle
    end,
})
