-- Immutable layout descriptions are separate from live nodes owned by a mount.
local ui_runtime = (function(host: any)
    local api: any = {}
    local brands: {[any]: string} = setmetatable({}, {__mode = "k"}) :: any
    local surfaces: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
    local function brand(kind: string, value: any): any
        brands[value] = kind
        return table.freeze(value)
    end
    api.valid = function(value: any, kind: string) return brands[value] == kind end
    api.builder = brand("Builder", {})
    local function view(kind: string, text: string): any
        return brand("View", {kind = kind, text = text, children = table.freeze({}), padding = 0})
    end
    api.row = function(_: any) return view("row", "") end
    api.column = function(_: any) return view("column", "") end
    api.text = function(_: any, label: string) return view("text", label) end
    local function withChildren(base: any, children: {any}): any
        local copy = table.clone(base)
        copy.children = table.freeze(children)
        return brand("View", copy)
    end
    api.child = function(base: any, child: any): any
        local children = table.clone(base.children)
        table.insert(children, table.freeze({view = child}))
        return withChildren(base, children)
    end
    api.keyed_rows = function(base: any, items: {any}, key: (any) -> any, render: (any) -> any): any
        local children = table.clone(base.children)
        for _, item in ipairs(items) do
            table.insert(children, table.freeze({key = key(item), view = render(item)}))
        end
        return withChildren(base, children)
    end
    api.on_input = function(base: any, handler: () -> ()): any
        local copy = table.clone(base)
        copy.handler = handler
        return brand("View", copy)
    end
    api.padding = function(base: any, pixels: number): any
        local copy = table.clone(base)
        copy.padding = math.clamp(pixels, 0, 1024)
        return brand("View", copy)
    end

    local function unique(spec: any): boolean
        local seen: {[any]: boolean} = {}
        for _, entry in ipairs(spec.children) do
            if entry.key ~= nil then
                if seen[entry.key] then return false end
                seen[entry.key] = true
            end
            if not unique(entry.view) then return false end
        end
        return true
    end
    local function release(node: any)
        node.handler = nil
        if node.disconnect then node.disconnect() end
        for _, entry in ipairs(node.children) do release(entry.node) end
        host.destroy(node.raw)
    end
    local function patch(node: any, spec: any, parent: any, order: number): any
        if node and node.kind ~= spec.kind then
            release(node)
            node = nil
        end
        if not node then
            node = {kind = spec.kind, raw = host.create(spec.kind, parent), children = {}}
        end
        host.update(node.raw, spec.text, order, spec.padding)
        node.handler = spec.handler
        if node.handler and not node.disconnect then
            node.disconnect = host.connect(node.raw, function() if node.handler then node.handler() end end)
        elseif not node.handler and node.disconnect then
            node.disconnect()
            node.disconnect = nil
        end

        local keyed: {[any]: any} = {}
        local positional: {any} = {}
        for _, entry in ipairs(node.children) do
            if entry.key ~= nil then keyed[entry.key] = entry.node
            else table.insert(positional, entry.node) end
        end
        local nextChildren: {any} = {}
        local index = 0
        for i, entry in ipairs(spec.children) do
            local prior
            if entry.key ~= nil then
                prior = keyed[entry.key]
                keyed[entry.key] = nil
            else
                index += 1
                prior = positional[index]
            end
            table.insert(nextChildren, {key = entry.key, node = patch(prior, entry.view, node.raw, i)})
        end
        for _, removed in keyed do release(removed) end
        for i = index + 1, #positional do release(positional[i]) end
        node.children = nextChildren
        return node
    end
    api.surface = function(_: any): any return brand("Surface", {}) end
    api.mount = function(surface: any): () -> ()
        assert(not surfaces[surface], "UI surface already mounted")
        local mount: any = {}
        surfaces[surface] = mount
        return function()
            surfaces[surface] = nil
            if mount.root then release(mount.root) end
            if mount.screen then host.destroy(mount.screen) end
        end
    end
    api.update = function(surface: any, spec: any): boolean
        local mount = surfaces[surface]
        if not mount or not unique(spec) then return false end
        if not mount.screen then
            mount.screen = host.screen()
            if not mount.screen then return false end
        end
        mount.root = patch(mount.root, spec, mount.screen, 1)
        return true
    end
    return table.freeze(api)
end)(ui_host)
