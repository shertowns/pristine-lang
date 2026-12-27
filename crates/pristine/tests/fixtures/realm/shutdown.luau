local fs = require("@lune/fs")
local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local function run(panics, disconnectFails)
    local tree = rbx.deserializePlace(fs.readFile("output.rbxlx"))
    local queue, cache, reports = {}, {}, {}
    local native
    local function defer(step)
        table.insert(queue, coroutine.create(step))
    end
    local function flush()
        while #queue > 0 do
            local ok, err = coroutine.resume(table.remove(queue, 1))
            assert(ok, tostring(err))
        end
    end
    local function wrap(inst)
        return {
            instance = inst,
            GetService = function(_, name) return wrap(inst:GetService(name)) end,
            WaitForChild = function(_, name) return wrap(assert(inst:FindFirstChild(name))) end,
            BindToClose = function(_, handler)
                assert(not native, "duplicate native registration")
                native = handler
            end,
        }
    end
    local env = {game = wrap(tree), task = {defer = defer}, warn = function(s) table.insert(reports, s) end}
    local function load(inst)
        return luau.load(inst.Source, {environment = env, injectGlobals = true, debugName = inst.Name})()
    end
    env.require = function(target)
        local inst = target.instance
        if not cache[inst] then cache[inst] = load(inst) end
        return cache[inst]
    end
    local boot = tree.ServerScriptService.Boot
    load(boot)
    load(boot)
    local module = assert(cache[tree.ServerStorage.App])
    assert(module.start() == 42)
    local realm = module["$realm"]
    local app, copy = realm.app, realm.app
    assert(not app.close and not app.join and not app.spawner)
    local wake, observed, released, childDropped
    local work = {
        run = function(ctx)
            ctx.wait(function(signal)
                wake = signal
                return function() end
            end)
            if panics then error("original child panic") end
            return 42
        end,
        drop = function() childDropped = true end,
    }
    local admission = app.spawn(work)
    assert(admission.tag == "Ok")
    local completion = admission.completion
    assert(not completion.cancel and not completion.close)
    local blockedCleaned = 0
    local disconnects, siblingDrops = 0, 0
    local rejectedDrops = 0
    local blocked = copy.detach({
        run = function(ctx)
            ctx.wait(function()
                return function()
                    disconnects += 1
                    if disconnectFails then error("blocked disconnect failed", 0) end
                end
            end)
        end,
        drop = function()
            blockedCleaned += 1
            for _, submit in {copy.spawn, copy.detach} do
                local captureAlive = true
                local lateWork = {
                    run = function() error("rejected work ran") end,
                    drop = function()
                        assert(captureAlive)
                        captureAlive = false
                        rejectedDrops += 1
                    end,
                }
                local queued = #queue
                local rejected = submit(lateWork)
                assert(rejected.tag == "Err" and rejected.work == lateWork)
                assert(captureAlive and #queue == queued)
                rejected.work.drop()
            end
            copy.own(function() released = true end)
        end,
    }).completion
    local sibling = app.spawn({
        run = function(ctx) ctx.wait(function() return function() end end) end,
        drop = function() siblingDrops += 1 end,
    }).completion
    local resourceClosed = false
    app.own(function()
        assert(released and observed and blockedCleaned == 1 and siblingDrops == 1)
        local late = 0
        app.own(function() late += 1 end)
        assert(app.link(function() late += 1 end) == nil)
        assert(late == 2, "cleanup must not temporarily re-open the app")
        resourceClosed = true
        if panics then error("attached resource failure") end
    end)
    local function late() error("late handler ran") end
    local function observer()
        local rejection = realm.bindToClose(late)
        assert(rejection.tag == "Err" and rejection.handler == late)
        assert(not resourceClosed)
        local outcome = completion.await()
        assert(childDropped and outcome == completion.await())
        if panics then
            assert(outcome.tag == "Panicked")
            assert(string.find(outcome.panic.traceback, "shutdown:", 1, true))
        else
            assert(outcome.tag == "Done" and outcome.value == 42 and blockedCleaned == 0)
        end
        observed = true
    end
    assert(realm.bindToClose(observer).tag == "Ok")
    assert(realm.bindToClose(function() error("one handler failed") end).tag == "Ok")
    assert(realm.bindToClose(function() wake() end).tag == "Ok")
    flush()
    local returned = false
    defer(function() native(); returned = true end)
    flush()
    assert(rejectedDrops == 2)
    assert(returned and resourceClosed and observed and disconnects == 1)
    assert(sibling.await().tag == "Cancelled")
    local blockedOutcome = blocked.await()
    if disconnectFails then
        assert(blockedOutcome.tag == "Panicked" and blockedOutcome.panic.cause == "blocked disconnect failed")
        assert(string.find(reports[2], blockedOutcome.panic.traceback, 1, true))
    else
        assert(blockedOutcome.tag == "Cancelled")
    end
    assert(string.find(reports[1], "one handler failed", 1, true))
    assert(#reports == (if panics or disconnectFails then 2 else 1))
    if panics then
        local fault = completion.await().panic
        assert(string.find(reports[2], fault.traceback, 1, true))
        assert(string.find(reports[2], "original child panic", 1, true))
        assert(#fault.attached == (if disconnectFails then 2 else 1))
        if disconnectFails then assert(fault.attached[1] == blockedOutcome.panic) end
        assert(string.find(reports[2], "attached resource failure", 1, true))
    end
    assert(copy.detach(work).work == work and realm.bindToClose(late).tag == "Err")
end
for _, panics in {false, true} do
    for _, disconnectFails in {false, true} do run(panics, disconnectFails) end
end
