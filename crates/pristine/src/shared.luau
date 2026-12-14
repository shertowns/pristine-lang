-- Native arrays can enter through exported parameters, including inside nominal
-- values. Snapshot mutable descendants before publication, preserving brands.
local function immutable_snapshot(value: any): any
    if type(value) ~= "table" then return value end
    local id = nominal_types[value]
    local frozen = table.isfrozen(value)
    if frozen and id and frozen_snapshot_types[id] then return value end
    local copy: any = if frozen then nil else table.clone(value)
    for key, child in value do
        local nextChild = immutable_snapshot(child)
        if nextChild ~= child then
            if not copy then copy = table.clone(value) end
            copy[key] = nextChild
        end
    end
    if not copy then return value end
    if id then nominal_types[copy] = id end
    if atom_map_sizes and atom_map_sizes[value] then atom_map_sizes[copy] = atom_map_sizes[value] end
    return table.freeze(copy)
end

local shared = {}
function shared.atom(id: number, value: any): any
    local handle = seal(id, {identity = newproxy(false)})
    atom_values[handle] = immutable_snapshot(value)
    return handle
end
function shared.get(handle: any): any
    return atom_values[handle]
end
function shared.set(handle: any, value: any): true
    atom_values[handle] = immutable_snapshot(value)
    local watchers = if atom_watchers then atom_watchers[handle] else nil
    if watchers then
        local snapshot: {() -> ()} = {}
        for _, notify in watchers do table.insert(snapshot, notify) end
        for _, notify in snapshot do notify() end
    end
    return true
end
function shared.inout_transform(transform: (any) -> any): (any) -> any
    return function(working: any): any
        transform({get = function() return working end, set = function(nextValue) working = nextValue end})
        return working
    end
end
function shared.update(handle: any, transform: (any) -> any): true
    local nextValue = transform(atom_values[handle])
    return shared.set(handle, nextValue)
end
function shared.transact(handle: any, transition: any, ...: any): any
    local draft = atom_values[handle]
    local slot = {get = function() return draft end, set = function(value: any) draft = value end}
    local result = transition(slot, ...)
    if result.tag == "Ok" then shared.set(handle, draft) end
    return result
end
function shared.len(set: any): number
    local n = 0
    for _ in set do n += 1 end
    return n
end
function shared.items(set: any, order: string): {any}
    local out: {any} = {}
    for key in set do table.insert(out, key) end
    if order == "scalar" then
        table.sort(out)
    elseif order == "bool" then
        table.sort(out, function(a: any, b: any): boolean
            return (not a) and b
        end)
    end
    return out
end
function shared.contains(set: any, key: any): boolean
    return set[key] == true
end
function shared.insert(set: any, key: any): any
    if set[key] then return set end
    local nextSet = table.clone(set)
    nextSet[key] = true
    return seal(nominal_types[set], nextSet)
end
function shared.remove(set: any, key: any): any
    if not set[key] then return set end
    local nextSet = table.clone(set)
    nextSet[key] = nil
    return seal(nominal_types[set], nextSet)
end
function shared.filter(set: any, predicate: (any) -> boolean): any
    local nextSet = {} :: {[any]: boolean}
    for key in set do
        if predicate(key) then nextSet[key] = true end
    end
    return seal(nominal_types[set], nextSet)
end
function shared.remove_all(set: any, gone: any): any
    return shared.filter(set, function(key) return gone[key] == nil end)
end
