local function snapshot(value: any): any
    if type(value) == "table" and not table.isfrozen(value) then
        for _, child in value do snapshot(child) end
        table.freeze(value)
    end
    return value
end
