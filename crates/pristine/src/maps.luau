--@helper map_new
local function map_new(id: number): any
    local root = seal(id, {})
    map_sizes[root] = 0
    return root
end

--@helper map_get
local function map_get(root: any, path: {any}): any
    local node = root
    for _, key in path do
        node = node[key]
        if node == nil then error(profile_guards().controlExit(failure), 0) end
    end
    if node == present_none then return nil end
    return node
end

--@helper map_get_scalar
local function map_get_scalar(root: any, key: any): any
    local node = root[key]
    if node == nil then error(profile_guards().controlExit(failure), 0) end
    if node == present_none then return nil end
    return node
end

--@helper map_get_scalar_or
local function map_get_scalar_or(root: any, key: any, fallback: any): any
    local node = root[key]
    if node == nil then return fallback end
    if node == present_none then return nil end
    return node
end

--@helper map_option_get
local function map_option_get(root: any, path: {any}, boxed: number?): any
    local node = root
    for _, key in path do
        node = node[key]
        if node == nil then return nil end
    end
    local value = if node == present_none then nil else node
    return if boxed ~= nil then seal(boxed, {p_0 = value}) else value
end

--@helper map_option_get_scalar
local function map_option_get_scalar(root: any, key: any, boxed: number?): any
    local node = root[key]
    if node == nil then return nil end
    local value = if node == present_none then nil else node
    return if boxed ~= nil then seal(boxed, {p_0 = value}) else value
end

--@helper map_set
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

--@helper map_snapshot
-- Values placed in a map are already snapshots. Only its flat root is private.
local function map_snapshot(root: any): any
    if not table.isfrozen(root) then table.freeze(root) end
    return root
end

--@helper map_set_local
local function map_set_local(root: any, key: any, value: any): any
    local size = map_sizes[root]
    if table.isfrozen(root) then
        local copy = table.clone(root)
        nominal_types[copy] = nominal_types[root]
        root = copy
    end
    map_sizes[root] = size + (if root[key] == nil then 1 else 0)
    root[key] = if value == nil then present_none else value
    return root
end

--@helper map_contains
local function map_contains(root: any, path: {any}): boolean
    local node = root
    for _, key in path do
        node = node[key]
        if node == nil then return false end
    end
    return true
end

--@helper map_remove map_contains
local function map_remove(root: any, path: {any}): any
    if not map_contains(root, path) then return root end
    local result = table.clone(root)
    local stack: {any} = {result}
    local node = result
    for i = 1, #path - 1 do
        local key = path[i]
        local child = table.clone(node[key])
        node[key] = child
        stack[i + 1] = child
        node = child
    end
    node[path[#path]] = nil
    for i = #path, 2, -1 do
        local child = stack[i]
        if next(child) == nil then
            stack[i - 1][path[i - 1]] = nil
        else
            table.freeze(child)
        end
    end
    map_sizes[result] = map_sizes[root] - 1
    return seal(nominal_types[root], result)
end

--@helper map_remove_local
local function map_remove_local(root: any, key: any): any
    if root[key] == nil then return root end
    local size = map_sizes[root]
    if table.isfrozen(root) then
        local copy = table.clone(root)
        nominal_types[copy] = nominal_types[root]
        root = copy
    end
    root[key] = nil
    map_sizes[root] = size - 1
    return root
end
