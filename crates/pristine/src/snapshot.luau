local function snapshot(value: any): any
    if type(value) == "table" and not table.isfrozen(value) then
        for _, child in value do snapshot(child) end
        table.freeze(value)
    end
    return value
end

-- Shallow
local function shallow_snapshot<T>(value: T): T
    if not table.isfrozen(value :: any) then table.freeze(value :: any) end
    return value
end
