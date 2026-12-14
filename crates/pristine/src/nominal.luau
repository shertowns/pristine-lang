local function seal<T>(id: number, value: T): T
    nominal_types[value] = id
    table.freeze(value :: any)
    return value
end

local function same_value(a: any, b: any, callable_types: {[number]: {[number]: boolean}}?): boolean
    if a == b then return true end
    if type(a) ~= "table" or type(b) ~= "table" then return false end
    local left, right = nominal_types[a], nominal_types[b]
    -- Compatible effect bounds and export wrappers preserve callable identity.
    if callable_types and left and right and callable_types[left] and callable_types[right] then
        return a.identity == b.identity
    end
    if left ~= right then return false end
    for key, value in a do
        if not same_value(value, b[key], callable_types) then return false end
    end
    for key in b do
        if a[key] == nil then return false end
    end
    return true
end
