-- Known fields use schema IDs on disk. A write copies unknown siblings from
-- the same record, including records nested inside string-keyed maps.
local function store_value(node: any, value: any, old: any, encoding: boolean): any
    local kind = node.kind
    if kind == "number" then
        assert(type(value) == "number" and value >= node.lo and value <= node.hi)
        if node.integer then assert(value % 1 == 0) end
    elseif kind == "string" then
        assert(type(value) == "string" and utf8.len(value) ~= nil)
    elseif kind == "bool" then
        assert(type(value) == "boolean")
    else
        assert(type(value) == "table")
        if kind == "map" then
            local result: any = {}
            local count = 0
            for key, child in value do
                assert(type(key) == "string" and utf8.len(key) ~= nil)
                result[key] = store_value(node.item, child, if type(old) == "table" then old[key] else nil, encoding)
                count += 1
            end
            return if encoding then result else node.finish(result, count)
        end
        local fields = node.fields
        local result: any = if encoding and type(old) == "table" then table.clone(old) else {}
        if kind == "enum" then
            local variant = if encoding then node.names[value.tag] else node.variants[value.variant]
            assert(variant, "unknown variant")
            if encoding then
                if result.variant ~= variant.id then result = {} end
                result.variant = variant.id
            else
                result.tag = variant.name
            end
            fields = variant.fields
        end
        for _, field in fields do
            if encoding then
                result[field.id] = store_value(field.node, value[field.key], result[field.id], true)
            else
                result[field.key] = store_value(field.node, value[field.id], nil, false)
            end
        end
        return if encoding then result else seal(node.id, result)
    end
    return value
end
