local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local dev = require("@lune/process").args[1] == "dev"
local function exercise(slow, fault)
    local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
    local native, wake
    local now, timers, scheduled, queue, reports = 0, {}, 0, {}, {}
    local function resume(thread)
        local ok, err = coroutine.resume(thread)
        assert(ok, tostring(err))
    end
    local function flush()
        while #queue > 0 do resume(table.remove(queue, 1)) end
    end
    local function advance(ms)
        now += ms
        for timer, due in timers do
            if due <= now then
                timers[timer] = nil
                resume(timer)
            end
        end
        flush()
    end
    local clock = {
        defer = function(step) table.insert(queue, coroutine.create(step)) end,
        delay = function(seconds, step)
            assert(dev and seconds == 0.25)
            scheduled += 1
            local timer = coroutine.create(step)
            timers[timer] = now + seconds * 1000
            return timer
        end,
        cancel = function(timer) assert(timers[timer]); timers[timer] = nil end,
    }
    local function wrap(inst)
        return {
            instance = inst,
            GetService = function(_, name) return wrap(inst:GetService(name)) end,
            WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
            BindToClose = function(_, handler) assert(not native); native = handler end,
        }
    end
    local env = {game = wrap(tree), task = clock, warn = function(s) table.insert(reports, s) end}
    local cache = {}
    local function load(inst)
        return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
    end
    env.require = function(target)
        local inst = target.instance
        if not cache[inst] then cache[inst] = load(inst) end
        return cache[inst]
    end
    load(tree.ServerScriptService.Boot)
    local module = cache[tree.ServerStorage.App]
    local realm = module["$realm"]
    local count = module.counter()
    if fault then
        module.register_fault(realm.app, count)
        flush()
        assert(#reports == 0)
        clock.defer(native)
        flush()
        assert(module.total(count) == 1 and #reports == 1)
        assert(string.find(reports[1], "assertion failed", 1, true), reports[1])
        return
    end
    local healthy, disconnected, dropped, observed, released, returned = true, 0, 0, false, 0, false
    local function awaitLeaseWatch(ctx)
        assert(healthy)
        ctx.wait(function(signal)
            wake = signal
            return function() disconnected += 1; wake = nil end
        end)
        assert(not healthy)
        return true
    end
    local admission = realm.app.spawn({run = awaitLeaseWatch, drop = function() dropped += 1 end})
    assert(admission.tag == "Ok")
    realm.app.own(function()
        assert(module.total(count) == 1 and dropped == 1)
        observed = true
        released += 1
    end)
    module.register(realm.app, admission.completion, count)
    flush()
    clock.defer(function() native(); returned = true end)
    flush()
    assert(scheduled == (if dev then 3 else 0))
    advance(if slow then 249 else 0)
    assert(#reports == 0 and healthy and wake and not observed and released == 0)
    if slow then
        advance(2)
        assert(#reports == (if dev then 1 else 0))
        if dev then
            for _, fragment in {"BindToClose handler #1", "app task #1", "root close", "awaitLeaseWatch"} do
                assert(string.find(reports[1], fragment, 1, true), reports[1])
            end
        end
        advance(1000)
        assert(healthy and wake and disconnected == 0 and dropped == 0 and not returned and released == 0)
    end
    -- The statement after explicit close has not run while the worker is suspended.
    assert(module.total(count) == 0)
    healthy = false
    wake()
    flush()
    assert(disconnected == 1 and dropped == 1 and observed and released == 1 and returned)
    assert(next(timers) == nil)
    advance(1000)
    assert(#reports == (if slow and dev then 1 else 0))
end
exercise(false)
exercise(true)
exercise(false, true)
