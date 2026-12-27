-- Run one trusted two-client scenario in a fresh Lune process.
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
local loading, instruction
local function failure(reason)
    local issue = {message = tostring(reason), precision = "unavailable"}
    if instruction then issue.instruction = instruction end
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

-- Lune's stderr writes can yield. Flush outside the checked scenario
-- coroutine so a diagnostic cannot suspend a synchronous game or timer.
local logLimit = 65536
local messages, remaining = {}, logLimit
local function log(...)
    if remaining < 0 then return end
    if remaining == 0 then remaining = -1; return end
    local line = stdio.format(...) .. "\n"
    table.insert(messages, string.sub(line, 1, remaining))
    remaining -= #line
end

local function flushLogs()
    if #messages == 0 then return end
    local text = table.concat(messages)
    if remaining < 0 then
        local notice = "\n[linked runner log truncated]\n"
        -- Reserve room for the notice only if the caller actually overflowed.
        -- Back up to the start of the first omitted UTF-8 character.
        local cut = logLimit - #notice + 1
        while cut > 1 and bit32.band(string.byte(text,cut), 0xc0) == 0x80 do cut -= 1 end
        text = string.sub(text, 1, cut - 1) .. notice
    end
    stdio.ewrite(text)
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
    function event:disconnectAll()
        for _, connection in table.clone(callbacks) do connection:Disconnect() end
        assert(self:empty(), "client listener survived session teardown")
    end
    return event
end

-- Opt-in deterministic delivery for linked tests. A tick is simulated time.
-- Only the scenario can release work. The server and clients stay synchronous.
local function newQueue(limit)
    local log = {tick = 0, pending = 0, actions = {}}
    local pending = {}
    report.schedule = log
    local queue = {}
    local entries, lastId = {}, 0

    -- Reserve a log entry before changing the queue. An adapter may catch
    -- the immediate error, but a truncated schedule can never pass finish().
    local overflow
    local function step(action, id, fields, tick)
        if #log.actions >= limit then
            overflow = "delivery schedule exceeds " .. limit .. " steps"
            error(overflow)
        end
        local record = fields or {}
        record.action, record.id, record.tick = action, id, tick or log.tick
        if instruction then record.instruction = instruction.index end
        table.insert(log.actions, record)
    end

    local function add(event, send, source)
        local id = lastId + 1
        local fields = table.clone(event)
        fields.source = source
        step(if source then "duplicate" else "queue", id, fields)
        lastId = id
        entries[id] = {event = event, send = send, due = log.tick}
        table.insert(pending, id)
        log.pending = #pending
        log.pending_ids = pending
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
        step("delay", id, {due = entry.due + ticks})
        entry.due += ticks
    end

    function queue:duplicate(id)
        local entry = get(id)
        return add(entry.event, entry.send, id)
    end

    function queue:drop(id)
        get(id)
        step("drop", id)
        remove(id)
    end

    -- Inspect the next event without exposing frozen bytes or mutable
    -- schedule entries. Periodic remotes can interleave with gameplay.
    function queue:peek()
        local id = pending[1]
        if not id then return nil end
        for _, other in pending do
            if entries[other].due < entries[id].due then id = other end
        end
        local event = entries[id].event
        return id, event.remote, event.player, event.generation
    end

    function queue:deliver(id, remote, userId)
        local entry = get(id)
        local event = entry.event
        if instruction then instruction.event = table.clone(event) end
        assert(event.remote == remote and event.player == userId, "unexpected recipient or event " .. tostring(id))
        local nextId = self:peek()
        assert(id == nextId, "event " .. tostring(nextId) .. " is due before " .. tostring(id))
        step("deliver", id, nil, entry.due)
        remove(id)
        log.tick = entry.due
        entry.send()
    end

    local function finish()
        if overflow then error(overflow) end
        assert(log.pending == 0, "scenario left pending events")
        log.digest = serde.hash("sha256", serde.encode("json", log.actions))
    end
    return queue, enqueue, finish, step
end

-- The driver owns the instruction pointer. Scenarios provide actions, state
-- snapshots and projections for assertions, never the loop or delivery order.
local function play(ctx, scenario, program)
    local steps = program.steps
    assert(type(program.case) == "string" and type(steps) == "table" and #steps > 0
        and #steps <= 256, "invalid scripted schedule")
    local log = report.schedule
    log.case, log.observations, log.instructions = program.case, {}, #steps
    local driver = scenario.start(ctx, program.case)
    assert(type(driver.observe) == "function" and type(driver.checks) == "table"
        and type(driver.actions) == "table", "invalid scripted scenario")
    local checks = 0
    local q = ctx.queue
    local actions = {
        delay = function(id, ticks) q:delay(id, ticks) end,
        drop = function(id) q:drop(id) end,
        duplicate = function(id) q:duplicate(id) end,
        restart = function(index)
            local client = ctx:restart(index)
            if driver.restart then driver.restart(index, client) end
        end,
        shutdown = function() ctx:shutdown() end,
    }
    for i, words in steps do
        local op = words[1]
        instruction = {index = i, operation = op, tick = log.tick}
        if op == "deliver" then
            instruction.id, instruction.label = words[2], words[5]
            assert(#words >= 3 and #words <= 5, "invalid delivery")
            q:deliver(words[2], words[3], words[4])
        elseif driver.checks[op] then
            local label = words[2]
            assert(type(label) == "string" and #label > 0 and #words >= 3, "missing expectation")
            instruction.label = label
            instruction.expected = {table.unpack(words, 3)}
            checks += 1
        else
            local fn = actions[op] or driver.actions[op]
            assert(type(fn) == "function", "unknown instruction " .. tostring(op))
            local count, varargs = debug.info(fn, "a")
            assert(not varargs and #words == count + 1, "wrong instruction arity")
            if op == "delay" or op == "drop" or op == "duplicate" then instruction.id = words[2] end
            if op == "shutdown" then instruction.label = "shutdown" end
            fn(table.unpack(words, 2))
        end
        local state = driver.observe()
        assert(type(state) == "table" and next(state), "missing state observation")
        -- Snapshot before the next instruction can change a fixture-owned table.
        instruction.state = serde.decode("json", serde.encode("json", state))
        instruction.tick, instruction.pending = log.tick, log.pending
        if instruction.expected then
            local actual = driver.checks[op](instruction.state)
            instruction.actual = actual
            assert(type(actual) == "table" and #actual == #instruction.expected, "wrong expectation arity")
            for j, expected in instruction.expected do
                assert(actual[j] == expected, "unexpected state at " .. instruction.label)
            end
        end
        table.insert(log.observations, instruction)
        instruction = nil
    end
    report.outcome = "incomplete"
    assert(checks > 0, "schedule has no expectations")
    assert(#log.observations == #steps, "unused schedule instructions")
    assert(report.omitted == 0, "scripted event trace was truncated")
    return {checks = checks, instructions = #steps, final = log.observations[#steps].state}
end

-- Opt-in host for linked applications that use detached work and timers.
-- Only the scenario can advance time. Ties run in submission order, including
-- zero-duration sleeps. A detached client owns no work in its next session.
local function virtualTasks(ctx)
    local now, steps = 0, 0
    local ready, suspended = {}, {}
    local active
    local function incomplete(message)
        report.outcome = "incomplete"
        error(message, 0)
    end
    local function enqueue(session, seconds, thread, ...)
        assert(type(seconds) == "number" and seconds >= 0 and now+seconds < math.huge, "invalid delay")
        if #ready >= 4096 then incomplete("virtual task queue exceeded 4096 callbacks") end
        table.insert(ready, {at=now+seconds, session=session, thread=thread, arguments=table.pack(...)})
        return thread
    end
    local function schedule(session, seconds, fn, ...)
        return enqueue(session, seconds, coroutine.create(fn), ...)
    end
    local function close(i)
        local entry = table.remove(ready, i)
        coroutine.close(entry.thread)
    end
    local function host(session, unsupported)
        return {
            spawn=unsupported, wait=unsupported,
            defer=function(fn, ...) return schedule(session, 0, fn, ...) end,
            delay=function(t, fn, ...) return schedule(session, t, fn, ...) end,
            cancel=function(thread)
                for i, entry in ready do
                    if entry.thread == thread and entry.session == session then close(i); return end
                end
                error("unknown virtual timer")
            end,
        }
    end
    local function step(deadline)
        local index = nil
        for i, entry in ready do
            if entry.at <= deadline and (not index or entry.at < ready[index].at) then index = i end
        end
        if not index then return false end
        steps += 1
        if steps > 16384 then incomplete("virtual task limit exceeded") end
        local entry = table.remove(ready, index)
        now = entry.at
        local args, thread = entry.arguments, entry.thread
        active = entry
        local ok, reason = coroutine.resume(thread, table.unpack(args, 1, args.n))
        active = nil
        if not ok then error(reason, 0) end
        if coroutine.status(thread) ~= "dead" then suspended[thread] = entry.session or false
        else suspended[thread] = nil end
        return true
    end
    function ctx:clock() return now end
    -- Simulate a yielding host call, including calls from a nested worker.
    -- Keep its session so retiring a client cancels its pending wake too.
    function ctx:wait(seconds)
        assert(active and coroutine.isyieldable(), "wait requires a virtual task")
        enqueue(active.session, seconds, coroutine.running())
        coroutine.yield()
    end
    function ctx:advance(seconds)
        assert(not active, "cannot advance the clock inside a virtual task")
        local deadline = now + seconds
        assert(seconds >= 0 and deadline < math.huge, "invalid virtual time")
        while step(deadline) do end
        now = deadline
    end
    function ctx:runTask(fn, ...)
        assert(not active, "cannot run a nested virtual task")
        local result = nil
        local thread = schedule(nil, 0, function(...) result = table.pack(fn(...)) end, ...)
        local deadline = now + 30
        while coroutine.status(thread) ~= "dead" do
            if not step(deadline) then incomplete("linked task suspended or exceeded 30 seconds") end
        end
        return table.unpack(result, 1, result.n)
    end
    local function stop(session)
        for i = #ready, 1, -1 do
            if ready[i].session == session then close(i) end
        end
        for thread, owner in suspended do
            if owner == session then
                if coroutine.status(thread) ~= "dead" then coroutine.close(thread) end
                suspended[thread] = nil
            end
        end
    end
    local function finish()
        if #ready ~= 0 then incomplete("scenario left virtual timers pending") end
        for thread in suspended do
            if coroutine.status(thread) ~= "dead" then incomplete("scenario left suspended virtual work") end
        end
    end
    return {host=host, stop=stop, finish=finish}
end

-- Optional services for fixtures which need a real Player lifecycle.
-- Leave PlayerRemoving inside the tree, as on the engine, then disconnect.
local function playerHost(ctx)
    local service = ctx:instance({ClassName="Players", PlayerAdded=signal(), PlayerRemoving=signal()})
    ctx.services.Players = service
    ctx.globals.Enum = setmetatable({PlayerPresence={Connected="Connected"}}, {__index=function(_,k) return rbx.Enum[k] end})
    local guid = 0
    ctx.services.HttpService = {GenerateGUID=function(_,braces)
        assert(not braces)
        guid += 1
        return string.format("00000000-0000-4000-8000-%012d",guid)
    end}
    function service:GetPlayers()
        local result = {}
        for _, p in ctx.players do
            if p.Parent == self then table.insert(result,p) end
        end
        return result
    end
    function ctx:presence(index, state)
        local p = assert(self.players[index])
        if p.Presence ~= state then
            p.Presence = state
            p:GetPropertyChangedSignal("Presence"):fire()
        end
    end
    function ctx:leave(index)
        local p = assert(self.players[index])
        if p.Parent ~= service then return end
        self:presence(index, "Leaving")
        service.PlayerRemoving:fire(p)
        p.Parent = nil
    end
    return function(p)
        local changed = signal()
        p.Parent, p.Presence = service, "Connected"
        p.CharacterAdded, p.CharacterRemoving = signal(), signal()
        function p:IsDescendantOf(root) return self.Parent == root end
        function p:GetPropertyChangedSignal(key) assert(key=="Presence"); return changed end
        service.PlayerAdded:fire(p)
    end
end

local function run(tree, scenario, args, program)
    assert(type(scenario.name) == "string" and (if program then scenario.queued and
        type(scenario.start) == "function" else type(scenario.run) == "function"), "invalid scenario")
    local limit = scenario.traceLimit or (if program then 512 else 64)
    assert(type(limit) == "number" and limit >= 0 and limit % 1 == 0, "invalid traceLimit")
    report.name = scenario.name
    report.players = scenario.players or {1, 2}
    local ctx = {players = {}, clients = {}, services = {}, globals = {}}
    local timers = if scenario.virtualTime then virtualTasks(ctx) else nil
    function ctx:signal() return signal() end
    local objects, playerIndex, generations = {}, {}, {}
    local enqueue, finish, step
    local scheduleLimit = scenario.scheduleLimit
    if scheduleLimit ~= nil then
        assert(scenario.queued and not program and type(scheduleLimit) == "number"
            and scheduleLimit >= 1 and scheduleLimit <= 4096 and scheduleLimit % 1 == 0, "invalid scheduleLimit")
    end
    if scenario.queued then
        ctx.queue, enqueue, finish, step = newQueue(scheduleLimit or 512)
    end
    function ctx:instance(object)
        objects[object] = true
        return object
    end
    local join = if scenario.playerServices then playerHost(ctx) else nil
    assert(#report.players == 2 and report.players[1] ~= report.players[2], "expected two distinct players")
    local function newPlayer(index)
        local id = report.players[index]
        assert(type(id) == "number" and id % 1 == 0 and math.abs(id) <= 9007199254740991, "invalid player ID")
        local player = ctx:instance({ClassName = "Player", UserId = id})
        generations[player] = (generations[ctx.players[index]] or 0) + 1
        ctx.players[index] = player
        playerIndex[player] = index
        if join then join(player) end
    end
    for index = 1, 2 do newPlayer(index) end
    if scenario.setup then scenario.setup(ctx, args) end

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
    local function endSession(session)
        if timers then timers.stop(session) end
        -- Model disposal of the simulated RemoteEvent endpoints. This leaves
        -- the production client realm and scheduler unchanged.
        for _, pair in channels do
            local outbound = pair.outbound[session]
            if outbound then outbound:disconnectAll() end
            pair.outbound[session] = nil
        end
    end
    function ctx:shutdown()
        assert(shutdown and not report.shutdown, "expected exactly one server shutdown")
        -- Server close handlers can yield across a client heartbeat.
        -- Retire client timers and endpoints before advancing that clock.
        if timers then
            for _, session in self.players do endSession(session) end
        end
        if timers then self:runTask(shutdown) else shutdown() end
        for name, pair in channels do
            assert(pair.inbound:empty(), "server listener survived shutdown on " .. name)
        end
        if program and not timers then
            for _, session in self.players do endSession(session) end
        end
        report.shutdown = true
    end

    local function boot(index)
        local realm = if index then "client" else "server"
        local session = if index then ctx.players[index] else nil
        -- A shared player service cannot represent two LocalPlayers. Build
        -- overlays afresh on every boot, including a same-user restart.
        local client = if index and scenario.client then scenario.client(ctx, index, session) else {}
        local services = client.services or {}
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
                return services[name] or ctx.services[name] or wrap(tree:GetService(name))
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
        for name, value in client.globals or {} do env[name] = value end
        env._G, env.game, env.print = {}, wrap(tree), log
        env.warn = function(message) error(message, 0) end
        env.typeof = function(value) return if objects[value] then "Instance" else typeof(value) end
        local function unsupported()
            report.outcome = "incomplete"
            error("linked runner requires synchronous work", 0)
        end
        env.task = {defer = unsupported, delay = unsupported, spawn = unsupported, wait = unsupported}
        if timers then
            env.task = timers.host(session, unsupported)
            env.os = table.clone(os)
            env.os.clock = ctx.clock
        end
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
            if join then self:leave(index) end
            endSession(old)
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
    local result = if program then play(ctx, scenario, program) else scenario.run(ctx, args)
    report.outcome = "incomplete"
    if finish then finish() end
    if timers then timers.finish() end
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
    local program
    if argv[4] == "--schedule-v1" then
        assert(#argv == 5 and #argv[5] <= 65536, "expected one bounded schedule")
        program = serde.decode("json", argv[5])
        assert(type(program) == "table", "invalid schedule")
    end
    local worker = coroutine.create(function()
        return xpcall(function() run(tree, scenario(), {table.unpack(argv, 4)}, program) end, failure)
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
flushLogs()
if not ok then report.error = issue end
if report.schedule and argv[4] == "--schedule-v1" then
    local log = report.schedule
    log.digest = serde.hash("sha256", serde.encode("json", log.actions))
    log.delivered_ids, log.dropped_ids = {}, {}
    for _, action in log.actions do
        if action.action == "deliver" then table.insert(log.delivered_ids, action.id) end
        if action.action == "drop" then table.insert(log.dropped_ids, action.id) end
    end
end
local encoded, text = pcall(serde.encode, "json", report)
if not encoded then
    report.outcome, report.completed, report.result = "invalid_result", false, nil
    report.error = {message = tostring(text), precision = "unavailable"}
    text = serde.encode("json", report)
end
print(text)
if not report.completed then process.exit(1) end
