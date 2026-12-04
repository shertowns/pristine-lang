local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local process = require("@lune/process")
local place = rbx.deserializePlace(fs.readFile(assert(process.args[1])))

local function resume(thread, ...)
    local ok, err = coroutine.resume(thread, ...)
    assert(ok, if type(err) == "table" then tostring(err.cause).."\n"..tostring(err.traceback) else tostring(err))
end

local function world(mode, field)
    local queue, cache = {}, {}
    local env = {task = {defer = function(f) table.insert(queue, f) end}, warn = error}
    env.game = {GetService = function(_, name)
        return {WaitForChild = function(_, child) return place:GetService(name)[child] end}
    end}
    local shutdown
    env.game.BindToClose = function(_, handler) shutdown = handler end
    local function run(inst)
        return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
    end
    env.require = function(inst)
        if not cache[inst] then cache[inst] = run(inst) end
        return cache[inst]
    end

    local key = "Player_42"
    local legacy = {inventory = {"divingBell"}, schemaVersion = 2}
    local data = {tutorialCompleted = field, untouched = legacy}
    local w = {starts = 0, ends = 0, connections = 0, disconnects = 0, touches = 0, live = true, data = data, key = key}
    local signal = {}
    function signal:Connect(callback)
        assert(self == signal)
        if mode == "connect error" then error("Connect failed") end
        assert(not w.listener)
        w.listener = callback
        w.connections += 1
        local connection = {}
        function connection:Disconnect()
            assert(self == connection and w.listener == callback)
            w.listener = nil
            w.disconnects += 1
        end
        return connection
    end
    local profile = {OnSessionEnd = signal}
    function profile:IsActive()
        assert(self == profile)
        if mode == "lost before write" and w.touches > 0 then w.live = false end
        return w.live
    end
    function profile:EndSession()
        assert(self == profile and w.live and not w.listener)
        w.ends += 1
        assert(w.ends == 1, "duplicate EndSession")
        -- Actual EndSession schedules its final save and can return before release.
    end
    setmetatable(profile, {
        __index = function(_, fieldName)
            assert(fieldName == "Data" and w.live and w.ends == 0, "inactive profile read")
            w.touches += 1
            return data
        end,
        __newindex = function() error("profile field replaced") end,
    })
    local store = {}
    function store:StartSessionAsync(actualKey, params)
        assert(self == store and actualKey == key)
        assert(type(params.Cancel) == "function")
        for option in params do assert(option == "Cancel") end
        w.starts += 1
        w.cancel = params.Cancel
        assert(params.Cancel() == (mode == "source refusal" or mode == "broken callback"))
        if mode == "nil" then return nil end
        if mode == "throw" then error("StartSessionAsync failed") end
        if mode == "blocked" or mode == "late" then
            w.blocked = coroutine.running()
            coroutine.yield()
            assert(params.Cancel(), "task cancellation did not reach blocked store")
            if mode == "blocked" then return nil end
        end
        return profile
    end

    run(place.ServerScriptService.Bootstrap)
    local root = assert(cache[place.ServerStorage.Profiles])
    assert(w.starts == 0 and root.open_profile == nil and not shutdown)
    w.api = root["$bindHost"]({ProfileStore = store})
    assert(type(shutdown) == "function", "realm did not start at binding")
    w.flush = function()
        local n = 0
        while #queue > 0 do
            n += 1
            assert(n < 500, "scheduler did not settle")
            resume(coroutine.create(table.remove(queue, 1)))
        end
    end
    w.externalEnd = function()
        w.live = false
        assert(w.listener)()
    end
    w.verify = function(ends, connections, touches)
        assert(w.starts == 1 and w.ends == ends, mode.." release count "..w.ends)
        assert(w.connections == connections and w.disconnects == connections and not w.listener, mode.." subscription count")
        assert(w.touches == touches, mode.." data accesses "..w.touches)
        assert(data.untouched == legacy and legacy.inventory[1] == "divingBell" and legacy.schemaVersion == 2)
    end
    return w
end

for _, row in {{false, true}, {true, true}, {"legacy", false}, {nil, false}} do
    local w = world("ordinary", row[1])
    local session = w.api.open_profile(w.key)
    assert(w.api.mark_tutorial_complete(session) == row[2])
    if row[2] then assert(w.data.tutorialCompleted == true)
    else assert(w.data.tutorialCompleted == row[1]) end
    w.verify(1, 1, if row[2] then 2 else 1)
end

do
    local w = world("ordinary close", false)
    w.api.close_profile(w.api.open_profile(w.key))
    w.verify(1, 1, 0)
end

for _, mode in {"throw", "nil", "source refusal", "broken callback", "connect error", "receiver refusal"} do
    local w = world(mode, false)
    local api = w.api
    if mode == "receiver refusal" then assert(api.refuse(w.key))
    else
        local open = if mode == "source refusal" then api.open_rejected elseif mode == "broken callback" then api.open_broken else api.open_profile
        assert(not api.mark_tutorial_complete(open(w.key)))
    end
    local acquired = mode ~= "throw" and mode ~= "nil"
    w.verify(if acquired then 1 else 0, if acquired and mode ~= "connect error" then 1 else 0, 0)
end

for _, mode in {"external end", "delayed signal", "lost before write"} do
    local w = world(mode, false)
    local session = w.api.open_profile(w.key)
    if mode == "external end" then w.externalEnd()
    elseif mode == "delayed signal" then w.live = false end
    assert(not w.api.mark_tutorial_complete(session))
    assert(w.data.tutorialCompleted == false)
    w.verify(0, 1, if mode == "lost before write" then 1 else 0)
end

for _, mode in {"blocked", "late", "cancel waiting", "external wake"} do
    local w = world(mode, false)
    local monitor = w.api.monitor(w.key)
    w.flush()
    local finish = coroutine.create(if mode == "external wake" then w.api.join_monitor else w.api.stop_monitor)
    resume(finish, monitor)
    w.flush()
    if mode == "external wake" then
        assert(coroutine.status(finish) == "suspended")
        w.externalEnd()
    elseif w.blocked then
        assert(coroutine.status(finish) == "suspended" and w.cancel())
        resume(w.blocked)
    end
    w.flush()
    assert(coroutine.status(finish) == "dead", mode.." did not finish")
    local activeRelease = mode == "late" or mode == "cancel waiting"
    w.verify(if activeRelease then 1 else 0, if mode == "blocked" then 0 else 1, 0)
end
