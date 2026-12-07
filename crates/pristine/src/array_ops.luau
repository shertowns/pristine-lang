local array_ops = {}

function array_ops.get(items: any, index: number, boxed: number?, sentinel: any): any
    if index < 0 or index >= #items then return nil end
    local item = items[index + 1]
    if sentinel ~= nil and item == sentinel then item = nil end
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

function array_ops.set(items: any, index: number, value: any): any
    if index < 0 or index >= #items then return nil end
    local copy = table.clone(items)
    copy[index + 1] = value
    return table.freeze(copy)
end

function array_ops.setInPlace(items: any, index: number, value: any): any
    if index < 0 or index >= #items then
        error("R0001: array index out of bounds", 0)
    end
    if table.isfrozen(items) then
        items = table.clone(items)
    end
    items[index + 1] = value
    return items
end

local function mergeSort(items: {any}, le: (any, any) -> boolean): {any}
    local n = #items
    if n <= 1 then return table.freeze(table.clone(items)) end
    local src = table.clone(items)
    local dst = table.create(n)
    local width = 1
    while width < n do
        local left = 1
        while left <= n do
            local mid = math.min(left + width - 1, n)
            local right = math.min(left + 2 * width - 1, n)
            local i = left
            local j = mid + 1
            local k = left
            while i <= mid and j <= right do
                if le(src[i], src[j]) then
                    dst[k] = src[i]
                    i += 1
                else
                    dst[k] = src[j]
                    j += 1
                end
                k += 1
            end
            while i <= mid do dst[k] = src[i]; i += 1; k += 1 end
            while j <= right do dst[k] = src[j]; j += 1; k += 1 end
            left += 2 * width
        end
        local tmp = src
        src = dst
        dst = tmp
        width *= 2
    end
    return table.freeze(src)
end

function array_ops.sort(items: any, isBool: boolean): any
    if isBool then
        return mergeSort(items, function(a: any, b: any): boolean
            return (if a then 1 else 0) <= (if b then 1 else 0)
        end)
    end
    return mergeSort(items, function(a: any, b: any): boolean
        return a <= b
    end)
end

function array_ops.sortBy(items: any, cmp: (any, any) -> number, sentinel: any): any
    if sentinel ~= nil then
        return mergeSort(items, function(a: any, b: any): boolean
            return cmp(if a == sentinel then nil else a, if b == sentinel then nil else b) <= 0
        end)
    end
    return mergeSort(items, function(a: any, b: any): boolean
        return cmp(a, b) <= 0
    end)
end
-- ArrayAt
local function array_at(items: any, index: number): any
    if index < 0 or index >= #items then
        error(profile_guards().controlExit(failure), 0)
    end
    return items[index + 1]
end
