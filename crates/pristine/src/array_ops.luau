local array_ops = {}

function array_ops.get(items: any, index: number, boxed: number?): any
    if index < 0 or index >= #items then return nil end
    local item = items[index + 1]
    return if boxed ~= nil then seal(boxed, {p_0 = item}) else item
end

function array_ops.push(items: any, value: any): any
    local copy = table.clone(items)
    table.insert(copy, value)
    return table.freeze(copy)
end

function array_ops.concat(a: any, b: any): any
    local copy = table.clone(a)
    for _, item in b do table.insert(copy, item) end
    return table.freeze(copy)
end

function array_ops.slice(items: any, start: number, finish: number): any
    local len = #items
    local lo = math.clamp(start, 0, len)
    local hi = math.clamp(finish, 0, len)
    local out: {any} = {}
    for i = lo + 1, hi do table.insert(out, items[i]) end
    return table.freeze(out)
end
-- ArrayAt
local function array_at(items: any, index: number): any
    if index < 0 or index >= #items then
        error(profile_guards().controlExit(failure), 0)
    end
    return items[index + 1]
end
