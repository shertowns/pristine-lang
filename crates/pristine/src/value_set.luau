-- Composite sets use the same persistent component-keyed trie as maps.
-- Each leaf retains the checked source key for filter predicates.
local value_set = {paths = {} :: {[number]: (any) -> {any}}}

function value_set.len(set: any): number
    return map_sizes[set]
end

local function compare_paths(a: {any}, b: {any}): boolean
    for i = 1, #a do
        local x = a[i]
        local y = b[i]
        if x ~= y then
            local tx = type(x)
            if tx == "number" or tx == "string" then
                return x < y
            elseif tx == "boolean" then
                return (not x) and y
            end
            return tostring(x) < tostring(y)
        end
    end
    return false
end

function value_set.items(set: any): {any}
    local out: {any} = {}
    local function collect(node: any)
        for _, child in node do
            if nominal_types[child] then
                table.insert(out, child)
            else
                collect(child)
            end
        end
    end
    collect(set)
    local pathOf = value_set.paths[nominal_types[set]]
    table.sort(out, function(a: any, b: any): boolean
        return compare_paths(pathOf(a), pathOf(b))
    end)
    return out
end

function value_set.contains(set: any, key: any): boolean
    local node = set
    for _, component in value_set.paths[nominal_types[set]](key) do
        node = node[component]
        if node == nil then return false end
    end
    return true
end

function value_set.insert(set: any, key: any): any
    return map_set(set, value_set.paths[nominal_types[set]](key), key)
end

function value_set.remove(set: any, key: any): any
    local path = value_set.paths[nominal_types[set]](key)
    local function without(node: any, depth: number): any
        local component = path[depth]
        local child = node[component]
        if child == nil then return node end
        local replacement = if depth == #path then nil else without(child, depth + 1)
        if child == replacement then return node end
        local copy = table.clone(node)
        copy[component] = replacement
        if depth == 1 then
            map_sizes[copy] = map_sizes[node] - 1
            return seal(nominal_types[node], copy)
        end
        return if next(copy) ~= nil then table.freeze(copy) else nil
    end
    return without(set, 1)
end

function value_set.filter(set: any, predicate: (any) -> boolean): any
    local removed = 0
    local function retain(node: any, root: boolean): any
        local copy: any = nil
        for component, child in node do
            local replacement = child
            if nominal_types[child] then
                if not predicate(child) then
                    replacement = nil
                    removed += 1
                end
            else
                replacement = retain(child, false)
            end
            if replacement ~= child then
                if not copy then copy = table.clone(node) end
                copy[component] = replacement
            end
        end
        if not copy then return node end
        if root then
            map_sizes[copy] = map_sizes[node] - removed
            return seal(nominal_types[node], copy)
        end
        return if next(copy) ~= nil then table.freeze(copy) else nil
    end
    return retain(set, true)
end

function value_set.remove_all(set: any, gone: any): any
    return value_set.filter(set, function(key) return not value_set.contains(gone, key) end)
end
