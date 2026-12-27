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
    assert(api.layout(s,1.25,340,9,15))
    local label
    for _, node in host.live do if node.kind == "text" then label = node end end
    assert(label.aspect == 1.25 and label.maxSize[1] == 340 and label.maxSize[2] == 250)
    assert(label.textLimits[1] == 9 and label.textLimits[2] == 15)
    for _, settings in {{0,1,1,5}, {1001,1,1,5}, {1,0,1,5}, {1,1,5,4}, {1,1,0,10}, {1,1,1,101}, {1,1,100,1000}} do
        assert(not api.layout(s,table.unpack(settings)) and not api.current(s) and host.live[label.id])
    end
    assert(not api.invalid_limits(s,true) and not api.invalid_limits(s,false) and host.live[label.id])
    assert(api.layout(s,1.25,340,1,100) and api.current(s))
    assert(label.textLimits[1] == 1 and label.textLimits[2] == 100)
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

host.setReady(false)
host.setSize(0,0)
runtime.withPayload(api.adaptive(s,a),function(owner)
    assert(not api.current(s) and not next(host.sizing))
    host.setReady(true)
    local screen = assert(next(host.sizing))
    assert(screen.fullBleed and not api.current(s) and count(host.live) == 1)
    host.setSize(640,320)
    assert(api.current(s))
    local function expect(name,text)
        local found = false
        for _,raw in host.live do
            if raw.kind == "text" then
                assert(raw.name == name and raw.text == text)
                found = true
            end
        end
        assert(found and count(host.sizing) == 1)
    end
    expect("wide","962")
    host.setSize(390,750)
    api.set(a,{9})
    expect("tall","1141")
    host.detach(screen)
    assert(not host.sizing[screen])
    expect("tall","1141")
    host.setSize(0,750)
    assert(not api.current(s))
    host.setReady(false)
    assert(not next(host.sizing))
    host.setSize(320,150)
    host.setReady(true)
    expect("wide","471")
    owner.take()()
end)
assert(not next(host.sizing) and not next(host.observers) and not next(host.live))
