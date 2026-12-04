local fs, luau = require("@lune/fs"), require("@lune/luau")
for level = 0, 2 do
    local function loadModule(path)
        return luau.load(luau.compile(fs.readFile(path), {optimizationLevel = level}))()
    end
    local m, tasks = loadModule("compiled.luau"), loadModule("tasks.luau")
    local turns, timers = {}, {}
    local function enqueue(step) table.insert(turns, step) end
    local now, registered, disconnected = 0, 0, 0
    local function timer(seconds, wake)
        registered += 1
        local ticket = {deadline = now + seconds, wake = wake, live = true}
        table.insert(timers, ticket)
        if seconds == 0 then wake() end -- notification during registration still suspends
        return function()
            assert(ticket.live)
            ticket.live = false
            disconnected += 1
            wake() -- a stale/reentrant notification must be harmless
        end
    end
    m["$setTaskHost"](tasks.host(enqueue, nil, timer))
    local main = coroutine.create(function()
        for _, retain in {false, true} do
            for _, forward in {false, true} do
                for _, cancel in {false, true} do
                    local seen = m.counter()
                    local ok, report = pcall(m.exercise, seen, retain, forward, cancel)
                    assert(ok == cancel, tostring(report))
                    if not ok then
                        assert(string.find(report.cause, "byte PANIC_BYTE", 1, true) and #report.attached == 0)
                    end
                    assert(m.count(seen) == 1 and now == 0)
                end
            end
        end
        assert(m.cleanup_order() == 123)
        assert(registered == 4 and disconnected == 4)
        assert(m.deadline_order() == 2 and now == 0.125)
        assert(m.zero_suspends() == 2)
        m.pause(8)
        assert(now == 8.125)
        local ok, reason = pcall(m.pause, -1)
        assert(not ok and string.find(reason, "R0002", 1, true))
    end)
    assert(coroutine.resume(main))
    while true do
        if #turns > 0 then
            table.remove(turns, 1)()
        else
            local first
            for _, ticket in timers do
                if ticket.live and (not first or ticket.deadline < first.deadline) then first = ticket end
            end
            if not first then break end
            now = first.deadline
            for _, ticket in timers do
                if ticket.live and ticket.deadline == now then ticket.wake() end
            end
        end
    end
    assert(coroutine.status(main) == "dead" and registered == disconnected)
end
