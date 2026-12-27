-- A Lifetime is a copyable view of an owned synchronous cleanup stack.
-- Store links outside the frozen value so publishing it in an atom keeps its
-- identity. Detaching a short-lived child removes it from its parent's list.
local lifetimeState: {[any]: any} = setmetatable({}, {__mode="k"}) :: any
local lifetimeRoots: {[any]: any} = setmetatable({}, {__mode="k"}) :: any

local function unlinkCleanup(list: any, node: any)
    if node.after then node.after.before = node.before else list.last = node.before end
    if node.before then node.before.after = node.after end
    node.after, node.before, node.action = nil, nil, nil
end

local function addCleanup(list: any, action: () -> ()): any
    if list.closed then action(); return nil end
    local entry: any = {before = list.last, action = action}
    if list.last then list.last.after = entry end
    list.last = entry
    return entry
end

local function closeLifetime(list: any)
    if list.closed then return end
    list.closed = true
    if list.parent then
        if list.entry.action then unlinkCleanup(list.parent, list.entry) end
        list.parent, list.entry = nil, nil
    end
    local failed, reason = false, nil :: any
    while list.last do
        local entry = list.last
        local action = entry.action
        unlinkCleanup(list, entry)
        local ok, err = pcall(action)
        if not ok and not failed then failed, reason = true, err end
    end
    if failed then error(reason, 0) end
end

local function lifetimeOwner(owner: any): any
    local list = lifetimeState[owner] or lifetimeRoots[owner]
    if list then return list end
    local root: any = {}
    lifetimeRoots[owner] = root
    owner.own(function() closeLifetime(root) end)
    return root
end

local function newLifetime(owner: any): any
    local parent = lifetimeOwner(owner)
    local depth = if parent.closed then 0 else (parent.depth or 0) + 1
    assert(depth <= 64, "lifetime nesting exceeds 64")
    local list: any = {depth = depth}
    local view = table.freeze({own = function(action: () -> ()) addCleanup(list, action) end})
    lifetimeState[view] = list
    local entry = addCleanup(parent, function() closeLifetime(list) end)
    if entry then list.parent, list.entry = parent, entry end
    return view
end

local function validLifetime(value: any): boolean
    return lifetimeState[value] ~= nil
end
local function lifetimeAlive(value: any): boolean
    return not lifetimeState[value].closed
end
local function endLifetime(value: any): true
    closeLifetime(lifetimeState[value])
    return true
end
local function onCleanup(owner: any, handler: any): true
    addCleanup(lifetimeOwner(owner), handler)
    return true
end
