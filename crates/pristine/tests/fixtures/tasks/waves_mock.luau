local queue = {}
local host = tasks.host(function(f) table.insert(queue, f) end)
mod["$setTaskHost"](host)
local function step()
    local ready = queue
    queue = {}
    for _, f in ready do f() end
end
for _, name in {"waves", "reversed_waves", "reversed_tie", "immediate_tie", "nested_waves"} do
    local result
    local thread = coroutine.create(function() result = mod[name]() end)
    assert(coroutine.resume(thread))
    while #queue > 0 do step() end
    assert(coroutine.status(thread) == "dead")
    print(level, name, result)
end

-- Engine callbacks own these suspended threads. Releasing both before one
-- scheduler step creates a tie. Stepping between releases commits arm two.
for _, separate in {false, true} do
    local threads = {}
    local function arm(i)
        return {run = function(ctx)
            return ctx.engine(function()
                threads[i] = coroutine.running()
                coroutine.yield()
                return i
            end, function() end)
        end, drop = function() end}
    end
    local winner
    local owner = coroutine.create(function()
        winner = host.group(true, {arm(1), arm(2)})[1]
    end)
    assert(coroutine.resume(owner))
    step()
    assert(coroutine.resume(threads[2]))
    if separate then
        step()
        assert(winner == nil)
    end
    assert(coroutine.resume(threads[1]))
    while #queue > 0 do step() end
    assert(coroutine.status(owner) == "dead")
    assert(winner == (if separate then 2 else 1))
end
