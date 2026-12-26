-- Run one trusted, synchronous two-client scenario in a fresh Lune process.
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")
local rbx = require("@lune/roblox")
local serde = require("@lune/serde")
local stdio = require("@lune/stdio")

local argv = process.args
local level = tonumber(argv[2] or "")
local report = {
    schema_version = 1, completed = false, shutdown = false, outcome = "invalid_input",
    level = level, requests = 0, responses = 0, omitted = 0,
}
local scripts, loaded = {}, {}
local loading
local function failure(reason)
    local issue = {message = tostring(reason), precision = "unavailable"}
    -- Protected callbacks can rethrow at a cleanup site. Prefer the original
    -- Luau chunk location when the VM supplies one from a loaded script.
    local source, line = string.match(issue.message, '^(%[string ".-"%]):(%d+): ')
    local frame = scripts[source]
    if frame then
        issue.line, issue.precision = tonumber(line), "generated_luau"
    else
        -- A callback may cross from client to server and back in one stack.
        local depth = 2
        while true do
            local name, at = debug.info(depth, "sl")
            if not name then break end
            frame = scripts[name]
            if frame then
                if at > 0 then issue.line, issue.precision = at, "generated_stack" end
                break
            end
            depth += 1
        end
        frame = frame or loading
    end
    if frame then
        issue.realm, issue.player, issue.script = frame.realm, frame.player, frame.script
    end
    return issue
end

local function log(...)
    stdio.ewrite(stdio.format(...) .. "\n")
end

local function signal()
    local callbacks = {}
    local event = {}
    function event:Connect(fn)
        local connection = {callback = fn}
        table.insert(callbacks, connection)
        function connection:Disconnect()
            local index = table.find(callbacks, self)
            if index then table.remove(callbacks, index) end
            self.callback = nil
        end
        return connection
    end
    function event:fire(...)
        for _, connection in table.clone(callbacks) do
            if connection.callback then connection.callback(...) end
        end
    end
    function event:empty() return next(callbacks) == nil end
    return event
end

-- Opt-in deterministic delivery for linked tests. A tick is simulated time.
-- Only the scenario can release work. The server and clients stay synchronous.
local function newQueue()
    local log = {tick = 0, pending = 0, actions = {}}
    local pending = {}
    report.schedule = log
    local queue = {}
    local entries, lastId = {}, 0

    local function step(action, id, fields)
        assert(#log.actions < 512, "delivery schedule exceeds 512 steps")
        local record = fields or {}
        record.action, record.id, record.tick = action, id, log.tick
        table.insert(log.actions, record)
    end

    local function add(event, send, source)
        lastId += 1
        local id = lastId
        entries[id] = {event = event, send = send, due = log.tick}
        table.insert(pending, id)
        log.pending = #pending
        log.pending_ids = pending
        local fields = table.clone(event)
        fields.source = source
        step(if source then "duplicate" else "queue", id, fields)
        return id
    end

    local function get(id)
        return assert(entries[id], "unknown or completed event " .. tostring(id))
    end

    local function remove(id)
        local entry = get(id)
        entries[id] = nil
        table.remove(pending, table.find(pending, id))
        log.pending = #pending
        if #pending == 0 then log.pending_ids = nil end
        return entry
    end

    local function enqueue(direction, remote, player, generation, data, deliver)
        -- Freeze bytes at send time. Even duplicate deliveries get fresh buffers.
        local bytes = buffer.tostring(data)
        return add({
            direction = direction, remote = remote, player = player.UserId,
            generation = generation, payload_sha256 = serde.hash("sha256", bytes),
        }, function() deliver(buffer.fromstring(bytes)) end)
    end

    -- Fixture-owned host completions (for example a confirmed saved snapshot).
    function queue:completion(name, fn)
        assert(type(name) == "string" and name ~= "" and type(fn) == "function", "invalid host completion")
        return add({direction = "host", remote = name}, fn)
    end

    function queue:delay(id, ticks)
        local entry = get(id)
        assert(type(ticks) == "number" and ticks > 0 and ticks % 1 == 0
            and ticks <= 9007199254740991 - entry.due, "invalid delay")
        entry.due += ticks
        step("delay", id, {due = entry.due})
    end

    function queue:duplicate(id)
        local entry = get(id)
        return add(entry.event, entry.send, id)
    end

    function queue:drop(id)
        remove(id)
        step("drop", id)
    end

    function queue:deliver(id, remote, userId)
        local entry = get(id)
        local event = entry.event
        assert(event.remote == remote and event.player == userId, "unexpected recipient or event " .. tostring(id))
        for _, other in pending do
            local due = entries[other].due
            assert(due > entry.due or (due == entry.due and other >= id),
                "event " .. tostring(other) .. " is due before " .. tostring(id))
        end
        remove(id)
        log.tick = entry.due
        step("deliver", id)
        entry.send()
    end

    local function finish()
        assert(log.pending == 0, "scenario left pending events")
        log.digest = serde.hash("sha256", serde.encode("json", log.actions))
    end
    return queue, enqueue, finish, step
end

local function run(tree, scenario, args)
    assert(type(scenario.name) == "string" and type(scenario.run) == "function", "invalid scenario")
    local limit = scenario.traceLimit or 64
    assert(type(limit) == "number" and limit >= 0 and limit % 1 == 0, "invalid traceLimit")
    report.name = scenario.name
    report.players = scenario.players or {1, 2}
    local ctx = {players = {}, clients = {}, services = {}, globals = {}}
    local objects, playerIndex, generations = {}, {}, {}
    local enqueue, finish, step
    if scenario.queued then
        ctx.queue, enqueue, finish, step = newQueue()
    end
    function ctx:instance(object)
        objects[object] = true
        return object
    end
    assert(#report.players == 2 and report.players[1] ~= report.players[2], "expected two distinct players")
    local function newPlayer(index)
        local id = report.players[index]
        assert(type(id) == "number" and id % 1 == 0 and math.abs(id) <= 9007199254740991, "invalid player ID")
        local player = ctx:instance({ClassName = "Player", UserId = id})
        generations[player] = (generations[ctx.players[index]] or 0) + 1
        ctx.players[index] = player
        playerIndex[player] = index
    end
    for index = 1, 2 do newPlayer(index) end
    if scenario.setup then scenario.setup(ctx) end

    local channels, events = {}, {}
    local function channel(name)
        if not channels[name] then
            channels[name] = {inbound = signal(), outbound = {}}
        end
        return channels[name]
    end
    local function trace(direction, name, player, data)
        if #events < limit then
            table.insert(events, {
                direction = direction, remote = name, player = player.UserId,
                bytes = buffer.len(data), after_shutdown = report.shutdown,
            })
            report.events = events
        else
            report.omitted += 1
        end
    end
    local function dispatch(direction, name, player, data, deliver)
        trace(direction, name, player, data)
        if enqueue then
            return enqueue(direction, name, player, generations[player], data, deliver)
        end
        deliver(data)
    end
    local function send(player, name, data)
        assert(typeof(data) == "buffer", "expected a request buffer")
        report.requests += 1
        return dispatch("to_server", name, player, data, function(payload)
            channel(name).inbound:fire(player, payload)
        end)
    end
    function ctx:send(index, name, data)
        return send(assert(self.players[index], "unknown sender"), name, data)
    end
    local shutdown
    function ctx:shutdown()
        assert(shutdown and not report.shutdown, "expected exactly one server shutdown")
        shutdown()
        for name, pair in channels do
            assert(pair.inbound:empty(), "server listener survived shutdown on " .. name)
        end
        report.shutdown = true
    end

    local function boot(index)
        local realm = if index then "client" else "server"
        local session = if index then ctx.players[index] else nil
        local cache = {}
        local function wrap(inst)
            local proxy = {instance = inst}
            function proxy:WaitForChild(name)
                local child = assert(inst:FindFirstChild(name), "missing child " .. name)
                return wrap(child)
            end
            function proxy:FindFirstChild(name)
                local child = inst:FindFirstChild(name)
                return if child then wrap(child) else nil
            end
            function proxy:IsA(class) return inst:IsA(class) end
            function proxy:GetService(name)
                return ctx.services[name] or wrap(tree:GetService(name))
            end
            function proxy:BindToClose(fn)
                assert(not index and not shutdown, "unexpected shutdown registrar")
                shutdown = fn
            end
            if inst:IsA("RemoteEvent") then
                local name = inst.Name
                local pair = channel(name)
                if index then
                    if not pair.outbound[session] then pair.outbound[session] = signal() end
                    proxy.OnClientEvent = pair.outbound[session]
                    function proxy:FireServer(data) send(session, name, data) end
                else
                    proxy.OnServerEvent = pair.inbound
                    function proxy:FireClient(player, data)
                        assert(playerIndex[player], "unknown recipient")
                        assert(typeof(data) == "buffer", "expected a response buffer")
                        report.responses += 1
                        dispatch("to_client", name, player, data, function(payload)
                            local recipient = pair.outbound[player]
                            if recipient then recipient:fire(payload) end
                        end)
                    end
                end
            end
            return proxy
        end
        local env = table.clone(ctx.globals)
        env._G, env.game, env.print = {}, wrap(tree), log
        env.warn = function(message) error(message, 0) end
        env.typeof = function(value) return if objects[value] then "Instance" else typeof(value) end
        local function unsupported()
            report.outcome = "incomplete"
            error("linked runner requires synchronous work", 0)
        end
        env.task = {defer = unsupported, delay = unsupported, spawn = unsupported, wait = unsupported}
        local function load(inst)
            local frame = {realm = realm, script = inst:GetFullName(), player = if index then ctx.players[index].UserId else nil}
            local previous = loading
            loading = frame
            local bytecode = luau.compile(inst.Source, {optimizationLevel = level})
            local chunk = luau.load(bytecode, {
                environment = env, injectGlobals = true, debugName = realm .. (if index then tostring(index) else "") .. "/" .. frame.script,
            })
            scripts[debug.info(chunk, "s")] = frame
            table.insert(loaded, frame)
            report.loaded = loaded
            local value = chunk()
            loading = previous
            return value
        end
        local entry
        env.require = function(proxy)
            local inst = proxy.instance
            if not entry then entry = inst end
            if not cache[inst] then cache[inst] = load(inst) end
            return cache[inst]
        end
        local folder = if index then tree.ReplicatedFirst else tree.ServerScriptService
        load(folder.Boot)
        return assert(cache[entry], "bootstrap did not load a module")
    end

    if enqueue then
        function ctx:restart(index)
            local old = assert(self.players[index], "unknown client")
            assert(not report.shutdown, "cannot restart after shutdown")
            for _, pair in channels do pair.outbound[old] = nil end
            newPlayer(index)
            step("restart", nil, {player = old.UserId, generation = generations[self.players[index]]})
            self.clients[index] = boot(index)
            return self.clients[index]
        end
    end
    report.outcome = "failed"
    ctx.server = boot(nil)
    ctx.clients[1] = boot(1)
    ctx.clients[2] = boot(2)
    local result = scenario.run(ctx, args)
    report.outcome = "incomplete"
    if finish then finish() end
    assert(report.shutdown, "scenario skipped shutdown")
    assert(type(result) == "table" and next(result), "scenario returned no result")
    report.result = result
end

local function main()
    assert(argv[3] and (level == 0 or level == 1 or level == 2),
        "usage: lune run tools/linked-runner.luau PLACE.rbxlx LEVEL SCENARIO.luau [ARG ...]")
    local tree = rbx.deserializePlace(fs.readFile(argv[1]))
    local scenario = luau.load(fs.readFile(argv[3]), {
        environment = {print = log, warn = log, roblox = rbx}, injectGlobals = true, debugName = argv[3],
    })
    local worker = coroutine.create(function()
        return xpcall(function() run(tree, scenario(), {table.unpack(argv, 4)}) end, failure)
    end)
    local resumed, ok, reason = coroutine.resume(worker)
    if coroutine.status(worker) ~= "dead" then
        report.outcome = "incomplete"
        coroutine.close(worker)
        error("scenario suspended before completion", 0)
    end
    assert(resumed, ok)
    if not ok then
        report.error = reason
    else
        report.outcome, report.completed = "passed", true
    end
end

local ok, issue = xpcall(main, failure)
if not ok then report.error = issue end
local encoded, text = pcall(serde.encode, "json", report)
if not encoded then
    report.outcome, report.completed, report.result = "invalid_result", false, nil
    report.error = {message = tostring(text), precision = "unavailable"}
    text = serde.encode("json", report)
end
print(text)
if not report.completed then process.exit(1) end
