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
