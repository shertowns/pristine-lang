--@helper owned
-- An unfrozen record is reachable through exactly one mutable place.
local function owned<T>(id: number, value: T): T
    nominal_types[value] = id
    return value
end

--@helper writable_record owned
local function writable_record(value: any): any
    if table.isfrozen(value) then
        return owned(nominal_types[value], table.clone(value))
    end
    return value
end

--@helper write_path writable_record
local function write_path(root: any, path: {string}, value: any): any
    local result = writable_record(root)
    local current = result
    for i = 1, #path - 1 do
        local key = path[i]
        local child = writable_record(current[key])
        current[key] = child
        current = child
    end
    current[path[#path]] = value
    return result
end
