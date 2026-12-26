local function valid_array(value: any, valid_item: (any) -> boolean): boolean
    if type(value) ~= "table" or getmetatable(value) ~= nil or nominal_types[value] ~= nil then
        return false
    end
    local count, highest = 0, 0
    for key, item in next, value do
        if type(key) ~= "number" or key < 1 or key ~= math.floor(key) or not valid_item(item) then
            return false
        end
        count += 1
        highest = math.max(highest, key)
    end
    return count == highest
end

-- Snapshot by the checked array shape. A frozen outer table may still contain
-- mutable raw arrays when it entered through an exported Luau parameter.
local stable_array_depth: {[any]: number} = setmetatable({}, {__mode = "k"}) :: any
local function array_snapshot<T>(items: {T}, levels: number): {T}
    if levels == 1 then
        return if table.isfrozen(items) then items else table.freeze(table.clone(items)) :: {T}
    end
    if (stable_array_depth[items] or 0) >= levels then return items end
    local copy: {T}? = if table.isfrozen(items) then nil else table.clone(items)
    for i, item in items do
        -- At intermediate levels only absent Option<Array<...>> elements
        -- have a non-table representation (the private None sentinel).
        if type(item) ~= "table" then continue end
        local inner = array_snapshot(item :: any, levels - 1)
        if inner ~= (item :: any) then
            if not copy then copy = table.clone(items) end
            (copy :: {T})[i] = inner :: any
        end
    end
    local result = if copy then table.freeze(copy) else items
    stable_array_depth[result] = levels
    return result
end
