local nominal_types = setmetatable({} :: {[any]: number}, {__mode = "k"})

local function seal<T>(id: number, value: T): T
    nominal_types[value] = id
    table.freeze(value :: any)
    return value
end

local function same_value(a: any, b: any): boolean
    if a == b then return true end
    if type(a) ~= "table" or type(b) ~= "table" or nominal_types[a] ~= nominal_types[b] then
        return false
    end
    for key, value in a do
        if not same_value(value, b[key]) then return false end
    end
    for key in b do
        if a[key] == nil then return false end
    end
    return true
end
