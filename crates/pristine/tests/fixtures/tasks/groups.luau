--!strict
local tasks = require("./tasks")
local compiled = require("./compiled")
local turns: {() -> ()} = {}
local function enqueue(f: () -> ()) table.insert(turns, f) end
local function step() assert(table.remove(turns, 1))() end
local acquired, released = 0, 0
local host = tasks.host(enqueue, function(_, phase)
    if phase == "released" then released += 1 else acquired += 1 end
end)
compiled["$setTaskHost"](host)
local main = coroutine.create(function()
    for _, key in {"n", "safe", "p_0"} do
        assert(compiled.receive_map(key) == 1 and compiled.race_maps(key) == 1)
    end
    assert(compiled.order() == 123)
    assert(compiled.tuple_and_captures() == 18)
    assert(compiled.delayed_first() == 2)
    compiled.branch_lifetime()
    compiled.branch_cleanup()
    compiled.transfer()
    assert(acquired == 2 and released == 2)
    assert(not pcall(compiled.sibling_panic))
    assert(not pcall(compiled.cleanup_panic))
    compiled.branch_exit()
    assert(acquired == 5 and released == 5)
    compiled.cancelled_delivery()
    assert(acquired == 6 and released == 6)
    compiled.records()
    assert(acquired == 8 and released == 8)
    local delivered, report: unknown = pcall(compiled.aborted_winner)
    assert(not delivered and #(report :: tasks.Panic).attached == 1)
    assert(acquired == 10 and released == 10)
    compiled.optional(true)
    compiled.optional(false)
    assert(acquired == 12 and released == 12)
    for _, normal in {true, false} do
        local ok, reason: unknown = pcall(compiled.try_with_broken_cleanup, normal)
        local cause = if type(reason) == "table" then (reason :: tasks.Panic).cause else reason
        assert(not ok and string.find(tostring(cause), "R0002"))
    end
    assert(acquired == 14 and released == 14)
end)
assert(coroutine.resume(main))
while #turns > 0 do step() end
assert(coroutine.status(main) == "dead")

-- The scheduler has selected a winner while another arm is inside an engine
-- call. Only the engine can resume that arm, even if the group owner exits.
for _, abort in {false, true} do
    local scope = tasks.newScope(enqueue)
    local engineThread: thread? = nil
    local engineDrops, winnerDrops, deliveries = 0, 0, 0
    local function ticket(drop: () -> ()): any
        return host.record({lease = {drop = drop}}, {"lease"}, function() end)
    end
    local owner = scope.spawn({run = function()
        local result = host.group(true, {
            {run = function(ctx)
                return ctx.engine(function()
                    engineThread = coroutine.running()
                    coroutine.yield()
                    return ticket(function() engineDrops += 1 end)
                end, function(value: any) value.drop() end)
            end, drop = function() end},
            {run = function() return ticket(function() winnerDrops += 1 end) end, drop = function() end},
        })
        assert(engineDrops == 1 and winnerDrops == 0)
        deliveries += 1
        result[1].drop()
        return true
    end, drop = function() end})
    while #turns > 0 do step() end
    local drain = coroutine.create(if abort then scope.close else scope.join)
    assert(coroutine.resume(drain))
    while #turns > 0 do step() end
    assert(coroutine.status(drain) == "suspended" and deliveries == 0 and winnerDrops == 0)
    assert(coroutine.resume(assert(engineThread)))
    while #turns > 0 do step() end
    assert(coroutine.status(drain) == "dead")
    assert(owner.await().tag == (if abort then "Cancelled" else "Done"))
    assert(deliveries == (if abort then 0 else 1))
    assert(winnerDrops == 1 and engineDrops == 1)
end

-- Losing-result cleanup fails after election. Delivery of the winner aborts.
local count = {0, 0}
local function work(i: number): tasks.Work<any>
    return {run = function()
        return host.record({x = {drop = function()
            count[i] += 1
            if i == 2 then error("cleanup failed", 0) end
        end}}, {"x"}, function() end)
    end, drop = function() end}
end
local observer = coroutine.create(function()
    local ok, fault: unknown = pcall(host.group, true, {work(1), work(2)})
    assert(not ok and (fault :: tasks.Panic).cause == "cleanup failed")
end)
assert(coroutine.resume(observer))
while #turns > 0 do step() end
assert(coroutine.status(observer) == "dead" and count[1] == 1 and count[2] == 1)

-- Both arms wake in one host turn, in reverse order.
local notify: {() -> ()} = {}
local function pending(i: number): tasks.Work<any>
    return {run = function(ctx)
        ctx.wait(function(callback)
            notify[i] = callback
            return function() end
        end)
        return i
    end, drop = function() end}
end
local race = coroutine.create(function()
    assert(host.group(true, {pending(1), pending(2)})[1] == 1)
end)
assert(coroutine.resume(race))
while #turns > 0 do step() end
notify[2]()
notify[1]()
while #turns > 0 do step() end
assert(coroutine.status(race) == "dead")

-- Cancellation during the loser's yielding finalizer also revokes delivery.
local parent = tasks.newScope(enqueue)
local releasing: thread? = nil
local drops = {0, 0}
local function yieldingWork(i: number): tasks.Work<any>
    return {run = function()
        return host.record({x = {drop = function()
            if i == 2 then
                releasing = coroutine.running()
                coroutine.yield()
            end
            drops[i] += 1
        end}}, {"x"}, function() end)
    end, drop = function() end}
end
local completion = parent.spawn({run = function(): never
    host.group(true, {yieldingWork(1), yieldingWork(2)})
    error("cancelled winner delivered")
end, drop = function() end})
while #turns > 0 do step() end
local close = coroutine.create(parent.close)
assert(coroutine.resume(close))
assert(coroutine.status(close) == "suspended" and drops[1] == 0 and drops[2] == 0)
assert(coroutine.resume(assert(releasing)))
while #turns > 0 do step() end
assert(completion.await().tag == "Cancelled" and drops[1] == 1 and drops[2] == 1)

for _, abort in {false, true} do
    local before = released
    local entered: thread? = nil
    local folder = compiled["$engineHandle"]({ClassName = "Folder", mockFolder = true, WaitForChild = function()
        entered = coroutine.running()
        coroutine.yield()
        return nil
    end})
    local scope = tasks.newScope(enqueue)
    local done = scope.spawn({run = function() return compiled.engine_probe(folder) end, drop = function() end})
    while #turns > 0 do step() end
    local drain = coroutine.create(if abort then scope.close else scope.join)
    assert(coroutine.resume(drain))
    while #turns > 0 do step() end
    assert(coroutine.status(drain) == "suspended" and released == before and acquired == before + 2)
    assert(coroutine.resume(assert(entered)))
    while #turns > 0 do step() end
    assert(done.await().tag == (if abort then "Cancelled" else "Done"))
    assert(coroutine.status(drain) == "dead" and released == before + 2)
end
