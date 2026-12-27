local api = require("./compiled")
local runtime = require("./tasks").host(function() error("unexpected wait") end)
api["$setTaskHost"](runtime)
local host = api["$uiHost"]
local function count(t)
    local n = 0
    for _ in t do n += 1 end
    return n
end
local function rows(n)
    local result = {}
    for i = 1,n do result[i] = i end
    return result
end
local function near(a,b) return math.abs(a-b) < 1e-6 end

local s, a = api.screen(), api.data()
host.setReady(false)
runtime.withPayload(api.watch(s,a), function(owner)
    api.set(a,{9})
    assert(not api.current(s) and not next(host.live))
    host.setReady(true)
    assert(api.current(s))
    local raw = assert(next(host.tweens))
    host.advance(0.5)
    assert(near(raw.groupTransparency,0.4))
    api.set(a,{})
    host.advance(0.5)
    assert(near(raw.groupTransparency,0.85))
    api.set(a,{9})
    assert(near(raw.groupTransparency,0.85))
    host.advance(1)
    assert(near(raw.groupTransparency,0.2) and host.live[raw.id] == raw)
    assert(not api.invalid(s) and not api.current(s) and host.live[raw.id])
    assert(api.tree(s,96) and count(host.live) == 97)
    assert(not api.tree(s,97) and count(host.live) == 97)

    api.set(a,rows(8192))
    assert(not api.current(s) and count(host.live) == 97)
    api.set(a,rows(8191))
    assert(api.current(s) and count(host.live) == 8193)
    api.set(a,{})
    assert(count(host.live) == 66 and count(host.tweens) == 64)
    host.advance(1)
    assert(count(host.live) == 2 and not next(host.tweens))
    assert(api.large_row(s,rows(2048)))
    local group, tween = next(host.tweens)
    assert(tween.duration == 10)
    api.set(a,{})
    assert(not next(host.tweens) and not host.live[group.id] and count(host.live) == 2)
    assert(api.large_row(s,rows(2047)))
    api.set(a,{})
    assert(count(host.tweens) == 1 and count(host.live) == 2050)
    local screen
    for _, node in host.live do if node.kind == "screen" then screen = node end end
    host.detach(screen)
    assert(api.current(s) and not host.live[screen.id] and count(host.live) == 2)
    api.set(a,{1,2})
    owner.take()()
end)
assert(not next(host.observers) and not next(host.tweens) and not next(host.live))
assert(host.stats.created == host.stats.destroyed)
