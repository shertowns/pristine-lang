local function display(value: any): string
    if type(value) ~= "table" then return tostring(value) end
    local name = names[nominal_types[value]]
    local parts = {}
    if value.tag then
        local index = 0
        while value["p_" .. index] ~= nil do
            table.insert(parts, display(value["p_" .. index]))
            index += 1
        end
        local payload = if index > 0 then "(" .. table.concat(parts, ", ") .. ")" else ""
        return name .. "." .. value.tag .. payload
    end
    local keys = {}
    for key in value do table.insert(keys, key) end
    table.sort(keys)
    for _, key in keys do
        table.insert(parts, string.sub(key, 3) .. ": " .. display(value[key]))
    end
    return name .. " { " .. table.concat(parts, ", ") .. " }"
end
print(display(result))
