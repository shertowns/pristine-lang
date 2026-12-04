-- A private identity distinct from every source value, including an empty array.
local function present_none() end

local map_sizes = setmetatable({} :: {[any]: number}, {__mode = "k"})

local function map_new(id: number): any
    local root = seal(id, {})
    map_sizes[root] = 0
    return root
end

local function map_get(root: any, path: {any}): any
    local node = root
    for _, key in path do
        node = node[key]
        if node == nil then error(failure, 0) end
    end
    if node == present_none then return nil end
    return node
end

local function map_set(root: any, path: {any}, value: any): any
    local result = table.clone(root)
    local node = result
    for i = 1, #path - 1 do
        local key = path[i]
        local child = if node[key] == nil then {} else table.clone(node[key])
        node[key] = child
        if node ~= result then table.freeze(node) end
        node = child
    end
    map_sizes[result] = map_sizes[root] + (if node[path[#path]] == nil then 1 else 0)
    node[path[#path]] = if value == nil then present_none else value
    if node ~= result then table.freeze(node) end
    return seal(nominal_types[root], result)
end
