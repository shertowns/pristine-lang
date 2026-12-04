local api = require("./compiled")
local tasks = require("./tasks")
local runtime = tasks.host(function() error("unexpected wait") end)
api["$setTaskHost"](runtime)
local host = api["$uiHost"]
local stats = host.stats
local function label(value)
    for _, node in host.live do
        if node.kind == "text" and node.text == value then return node end
    end
    error("missing " .. value)
end

local surface = api.surface()
assert(not api.initial(surface))
assert(not pcall(api.mount, {}))
host.setReady(false)
runtime.withPayload(api.mount(surface), function(owner)
    assert(not api.initial(surface))
    owner.take()()
end)
assert(stats.created == 0 and stats.connected == 0)
host.setReady(true)
runtime.withPayload(api.mount(surface), function(owner)
    assert(api.initial(surface))
    local ada, lin = label("Ada").parent, label("Lin").parent
    local points, handle = label("3"), lin.input
    assert(ada.order == 2 and lin.order == 3 and points.parent == lin)
    local created = stats.created
    assert(stats.connected == 2 and stats.disconnected == 0)
    assert(api.reordered(surface))
    assert(label("Ada").parent == ada and label("Lin").parent == lin)
    assert(ada.order == 3 and lin.order == 2 and label("7") == points)
    assert(lin.input == handle and stats.connected == 2 and stats.created == created)
    lin.input()
    assert(not api.duplicate(surface))
    assert(ada.order == 3 and lin.order == 2 and label("Lin").parent == lin)
    assert(label("7") == points and stats.created == created and stats.destroyed == 0)
    assert(api.removed(surface))
    assert(ada.order == 2 and label("Ada").parent == ada)
    assert(not host.live[lin.id] and not lin.input and stats.disconnected == 1)
    assert(stats.destroyed == 3)
    owner.take()()
end)
assert(not api.initial(surface))
assert(stats.connected == stats.disconnected and stats.created == stats.destroyed)
api.scoped()
assert(not next(host.live) and stats.connected == stats.disconnected and stats.created == stats.destroyed)
