local rawByHandle: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
local handleByRaw: {[any]: any} = setmetatable({}, {__mode = "kv"}) :: any
local owners: {[any]: boolean} = setmetatable({}, {__mode = "k"}) :: any

local nativeType: string = "Instance"
local function ordinary(raw: any): boolean
    return typeof(raw) == nativeType and grants[raw.ClassName] ~= nil
end

local function wrap(raw: any): EngineHandle?
    if not ordinary(raw) and not (typeof(raw) == nativeType and raw.ClassName == "Player") then return nil end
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
    if class == "Player" then return typeof(raw) == nativeType and raw.ClassName == "Player" end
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

local players = playerBindings(playersService, wrap, function(h: any): any
    assert(valid(h, "Player"), "invalid Player handle")
    return rawByHandle[h]
end, text)

return table.freeze({
    getPlayers = players.getPlayers,
    playerAdded = players.playerAdded,
    playerRemoving = players.playerRemoving,
    userId = players.userId,
    kick = players.kick,
    underPlayers = players.underPlayers,
    wrap = wrap, valid = valid,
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
        return owner
    end,
    dispose = function(owner)
        local raw = rawByHandle[owner]
        assert(owners[owner] and ordinary(raw), "invalid clone owner")
        rawByHandle[owner] = nil
        owners[owner] = nil
        raw:Destroy()
        return true
    end,
})
