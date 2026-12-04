--!strict
local compiled: any = require("./compiled")
local tasks = require("./tasks")
local queue: {() -> ()} = {}
local enqueued = 0
local host: any = tasks.host(function(step)
    enqueued += 1
    table.insert(queue, step)
end)
local realCapture = host.captureWork
local moves, senderDrops, workDrops, runs = 0, 0, 0, 0
host.captureWork = function(handles: {any}, body: any)
    assert(#handles == 1)
    local handle = handles[1]
    local work = realCapture({{move = function()
        local moved = handle.move()
        moves += 1
        local wrapped = table.clone(moved)
        wrapped.drop = function()
            senderDrops += 1
            moved.drop()
        end
        return wrapped
    end}}, body)
    return {run = function(ctx: any)
        runs += 1
        return work.run(ctx)
    end, drop = function()
        workDrops += 1
        work.drop()
    end}
end
compiled["$setTaskHost"](host)
local function check(f: () -> any, expected: any, turns: number, captures: number, executed: number)
    local prior = enqueued
    moves, senderDrops, workDrops, runs = 0, 0, 0, 0
    local thread = coroutine.create(function() assert(f() == expected) end)
    assert(coroutine.resume(thread))
    while #queue > 0 do assert(table.remove(queue, 1))() end
    assert(coroutine.status(thread) == "dead")
    assert(enqueued - prior == turns, tostring(enqueued - prior))
    assert(moves == captures and senderDrops == captures and workDrops == captures)
    assert(runs == executed)
end
check(compiled.accepted, 42, 2, 1, 1)
check(compiled.joined, true, 0, 1, 0)
check(compiled.closed, true, 0, 1, 0)
check(compiled.joining, true, 3, 2, 1)
local expired = compiled.borrowed()
check(function() return compiled.after_owner(expired) end, true, 0, 1, 0)
assert(not pcall(compiled.after_owner, {submit = expired.submit}))
