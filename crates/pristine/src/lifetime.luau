-- Lifetime references do not confer permission to close a caller's scope.
-- Scope transfers carry the tree with them, including through handle moves.
type LifetimeStep = () -> ()
local lifetimeState: {[any]: any} = setmetatable({}, {__mode="k"}) :: any

local function unlinkCleanup(list: any, node: any)
    if node.after then node.after.before = node.before else list.last = node.before end
    if node.before then node.before.after = node.after end
    node.after, node.before, node.action = nil, nil, nil
end

local function addCleanup(list: any, action: LifetimeStep): any
    if list.closed then action(); return nil end
    local entry: any = {before = list.last, action = action}
    if list.last then list.last.after = entry end
    list.last = entry
    return entry
end

type CleanupFailure = {cause: unknown, traceback: string, attached: {CleanupFailure}}
local function captureCleanup(reason: unknown): CleanupFailure
    local capture: ((unknown) -> CleanupFailure)? = task_state.capture
    if capture then return capture(reason) end
    return {cause=reason, traceback=debug.traceback(nil,2), attached={}}
end

local function closeLifetime(list: any)
    if list.closed then return end
    list.closed = true
    local parent: {children: {[any]: boolean}}? = list.parent
    if parent then
        parent.children[list] = nil
        list.parent = nil
    end
    local unlink: LifetimeStep? = list.unlink
    if unlink then unlink(); list.unlink = nil end
    local failure: any = nil
    while list.last do
        local entry = list.last
        local action = entry.action
        unlinkCleanup(list, entry)
        local ok, err = xpcall(function() action(); return true end, captureCleanup)
        if not ok then
            if failure then table.insert(failure.attached,err) else failure = err end
        end
    end
    if failure then error(failure, 0) end
end

-- Ordinary scopes are transparent to the depth bound. A retained Lifetime
-- below a transferred scope must see its new ancestors on the next attach.
local function adopt(parent: any, child: any)
    if not parent or parent.closed then return end
    local pending = {child}
    local cursor = 1
    while cursor <= #pending do
        local item = pending[cursor]
        assert(item ~= parent, "cyclic lifetime ownership")
        assert(item.depth + parent.depth <= 64, "lifetime nesting exceeds 64")
        for descendant in item.children do table.insert(pending,descendant) end
        cursor += 1
    end
    for _, item in pending do item.depth += parent.depth end
    parent.children[child] = true
    child.parent = parent
end

local function container(owner: any): any
    if lifetimeState[owner] then return lifetimeState[owner] end
    local anchor = owner.lifetimeAnchor
    if not anchor then return nil end
    if not anchor.tree then
        local tree: any = {depth=0, children={}}
        anchor.tree = tree
        anchor.adopt = function(parent: any) adopt(container(parent),tree) end
    end
    return anchor.tree
end

local function newLifetime(owner: {own: (LifetimeStep) -> (), link: ((LifetimeStep) -> LifetimeStep?)?}): any
    local list: any = {depth=1, children={}}
    adopt(container(owner),list)
    local view = table.freeze({own = function(action: LifetimeStep) addCleanup(list, action) end})
    lifetimeState[view] = list
    local function finish()
        list.unlink = nil
        closeLifetime(list)
    end
    -- Register at the actual point of ownership, interleaved with resources.
    -- Early termination removes its entry from that same stack.
    local parent = lifetimeState[owner]
    if parent then
        local entry = addCleanup(parent,finish)
        if entry then list.unlink = function() unlinkCleanup(parent,entry) end end
    elseif owner.link then
        list.unlink = owner.link(finish)
    else
        owner.own(finish)
    end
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
    owner.own(handler)
    return true
end
