local function seal<T>(id: number, value: T): T
    nominal_types[value] = id
    table.freeze(value :: any)
    return value
end

local function same_value(a: any, b: any, callable_types: {[number]: {[number]: boolean}}?): boolean
    if a == b then return true end
    if type(a) ~= "table" or type(b) ~= "table" then return false end
    local id = nominal_types[a]
    if id ~= nominal_types[b] then return false end
    -- Export wrappers can change invoke without changing callable identity.
    if callable_types and id and callable_types[id] then
        return a.identity == b.identity
    end
    for key, value in a do
        if not same_value(value, b[key], callable_types) then return false end
    end
    for key in b do
        if a[key] == nil then return false end
    end
    return true
end
