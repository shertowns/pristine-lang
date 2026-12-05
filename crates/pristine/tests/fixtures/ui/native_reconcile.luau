local api = require("./compiled")
local tasks = require("./tasks")
local runtime = tasks.host(function() error("unexpected wait") end)
api["$setTaskHost"](runtime)
local host = api["$uiHost"]
local stats = host.stats

local function byName(name)
    for _, node in host.live do
        if node.name == name then return node end
    end
    error("missing node " .. name)
end
local function allByName(name)
    local out = {}
    for _, node in host.live do
        if node.name == name then table.insert(out, node) end
    end
    table.sort(out, function(a, b) return a.order < b.order end)
    return out
end

local surface = api.make_surface()
local state = api.make_state()
assert(not surface.is_mounted or not api.is_open(state) == false)

-- Mount when PlayerGui is not ready yet; mount stays live and renders once ready + updated.
host.setReady(false)
runtime.withPayload(api.mount_hud(surface, state), function(owner)
    assert(stats.created == 0 and stats.connected == 0)
    host.setReady(true)
    api.reopen(state)
    local screen = byName("QuestHud")
    assert(screen.kind == "screen" and screen.displayOrder == 20 and screen.resetOnSpawn == false)
    local card = byName("QuestCard")
    assert(card.visible == true and card.zIndex == 10 and card.clips == true and card.gap == 10)
    assert(card.paddingEdges.top == 14 and card.paddingEdges.left == 16)
    assert(card.stroke and card.stroke.name == "CardRim")

    local close = byName("CloseButton")
    assert(close.kind == "button" and close.text == "X")
    assert(close.click and close.hover and close.press)
    local strokeRef = close.stroke
    assert(strokeRef and strokeRef.name == "RimStroke")
    assert(math.abs(strokeRef.thickness - 2.0) < 1e-6 and math.abs(strokeRef.transparency - 0.35) < 1e-6)

    local createdAfterMount = stats.created
    local connectedAfterMount = stats.connected

    -- Hover/press update the UIStroke record in place with zero node/connection churn.
    close.hover(true)
    assert(close.stroke == strokeRef and math.abs(strokeRef.transparency - 0.0) < 1e-6)
    close.press(true)
    assert(close.stroke == strokeRef and math.abs(strokeRef.thickness - 1.5) < 1e-6 and math.abs(strokeRef.transparency - 0.52) < 1e-6)
    close.press(false)
    close.hover(false)
    assert(close.stroke == strokeRef and math.abs(strokeRef.thickness - 2.0) < 1e-6 and math.abs(strokeRef.transparency - 0.35) < 1e-6)
    assert(stats.created == createdAfterMount and stats.connected == connectedAfterMount and stats.destroyed == 0)

    -- Clicking row 2 updates selected_id and moves ActiveRim with zero node churn.
    local rows = allByName("QuestRow")
    assert(#rows == 3 and rows[1].stroke and rows[1].stroke.name == "ActiveRim" and not rows[2].stroke)
    rows[2].click()
    assert(api.selected_id(state) == 2)
    assert(not rows[1].stroke and rows[2].stroke and rows[2].stroke.name == "ActiveRim")
    assert(stats.created == createdAfterMount and stats.connected == connectedAfterMount)

    -- Clicking close hides card; reopen restores visibility.
    close.click()
    assert(api.is_open(state) == false and card.visible == false)
    api.reopen(state)
    assert(api.is_open(state) == true and card.visible == true)

    owner.take()()
end)

assert(not next(host.live))
assert(stats.created == stats.destroyed and stats.connected == stats.disconnected)

-- Mutating state after dispose must not invoke any watcher or create nodes.
local createdBefore = stats.created
api.reopen(state)
assert(stats.created == createdBefore and not next(host.live))

-- Run built-in scoped_demo and confirm clean teardown.
api.scoped_demo()
assert(not next(host.live) and stats.created == stats.destroyed and stats.connected == stats.disconnected)
