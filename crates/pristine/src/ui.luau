-- Immutable layout descriptions are separate from live nodes owned by a mount.
local ui_runtime = (function(host: any, atom_values: any, atom_watchers: any)
    local api: any = {}
    local brands: {[any]: string} = setmetatable({}, {__mode = "k"}) :: any
    local surfaces: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
    local surfaceMeta: {[any]: {name: string, displayOrder: number, resetOnSpawn: boolean}} = setmetatable({}, {__mode = "k"}) :: any
    local EVENTS = {"input", "click", "hover", "press", "text_change", "submit"}
    local EMPTY_PADDING = table.freeze({top = 0, right = 0, bottom = 0, left = 0})
    local EMPTY_HANDLERS = table.freeze({})
    local EMPTY_CHILDREN = table.freeze({})

    local function brand(kind: string, value: any): any
        brands[value] = kind
        return table.freeze(value)
    end
    api.valid = function(value: any, kind: string) return brands[value] == kind end
    api.builder = brand("Builder", {})

    local function view(kind: string, text: string, spacerSize: {number}?): any
        return brand("View", {
            kind = kind,
            text = text,
            children = EMPTY_CHILDREN,
            padding = EMPTY_PADDING,
            gap = 0,
            visible = true,
            handlers = EMPTY_HANDLERS,
            spacerSize = spacerSize,
        })
    end
    local function withField(base: any, key: string, value: any): any
        local copy = table.clone(base)
        copy[key] = value
        return brand("View", copy)
    end

    for _, kind in ({"box", "row", "column", "scroll", "canvas"} :: {string}) do
        api[kind] = function(_: any) return view(kind, "") end
    end
    for _, kind in ({"text", "button"} :: {string}) do
        api[kind] = function(_: any, label: string) return view(kind, label) end
    end
    for method, spec in ({
        text_input = {"text_input", "placeholder"},
        image = {"image", "image"},
        image_url = {"image", "image"},
        image_button = {"image_button", "image"},
    } :: {[string]: {string}}) do
        local kind, field = spec[1], spec[2]
        api[method] = function(_: any, value: string) return withField(view(kind, ""), field, value) end
    end
    api.spacer = function(_: any, width: number, height: number)
        return view("spacer", "", table.freeze({math.clamp(width, 0, 4096), math.clamp(height, 0, 4096)}))
    end

    api.child = function(base: any, child: any): any
        local children = table.clone(base.children)
        table.insert(children, table.freeze({view = child}))
        return withField(base, "children", table.freeze(children))
    end
    api.keyed_rows = function(base: any, items: {any}, key: (any) -> any, render: (any) -> any): any
        local children = table.clone(base.children)
        for _, item in ipairs(items) do
            table.insert(children, table.freeze({key = key(item), view = render(item)}))
        end
        return withField(base, "children", table.freeze(children))
    end
    api.padding_edges = function(base: any, top: number, right: number, bottom: number, left: number): any
        return withField(base, "padding", table.freeze({
            top = math.clamp(top, 0, 1024),
            right = math.clamp(right, 0, 1024),
            bottom = math.clamp(bottom, 0, 1024),
            left = math.clamp(left, 0, 1024),
        }))
    end
    api.padding = function(base: any, pixels: number): any
        return api.padding_edges(base, pixels, pixels, pixels, pixels)
    end
    api.padding_xy = function(base: any, x: number, y: number): any
        return api.padding_edges(base, y, x, y, x)
    end
    api.background = function(base: any, color: any, transparency: number): any
        return withField(base, "background", table.freeze({color = color, transparency = math.clamp(transparency, 0, 1)}))
    end
    api.stroke = function(base: any, color: any, thickness: number, transparency: number, mode: any, position: any): any
        return withField(base, "stroke", table.freeze({
            color = color,
            thickness = math.max(thickness, 0),
            transparency = math.clamp(transparency, 0, 1),
            mode = mode,
            position = position,
        }))
    end
    for method, field in ({
        name = "name", size = "size", position = "position", anchor = "anchor",
        visible = "visible", z_index = "zIndex", clips = "clips", corner = "corner",
        stroke_name = "strokeName", text_color = "textColor", font = "font",
        text_align = "textAlign", text_y_align = "textYAlign", text_wrapped = "textWrapped",
        text_scaled = "textScaled", image_color = "imageColor", scale_type = "scaleType",
        align_h = "alignH", align_v = "alignV", value = "value", clear_on_focus = "clearOnFocus",
    } :: {[string]: string}) do
        api[method] = function(base: any, v: any): any return withField(base, field, v) end
    end
    for method, spec in ({
        gap = {"gap", 0, 1024},
        text_size = {"textSize", 1, 100},
        text_transparency = {"textTransparency", 0, 1},
        image_transparency = {"imageTransparency", 0, 1},
        group_transparency = {"groupTransparency", 0, 1},
    } :: {[string]: {any}}) do
        local field: string, lo: number, hi: number = spec[1], spec[2], spec[3]
        api[method] = function(base: any, v: number): any return withField(base, field, math.clamp(v, lo, hi)) end
    end

    local function withHandler(base: any, event: string, handler: any): any
        local handlers = table.clone(base.handlers)
        handlers[event] = handler
        return withField(base, "handlers", table.freeze(handlers))
    end
    for _, event in EVENTS do
        api["on_" .. event] = function(base: any, handler: any): any return withHandler(base, event, handler) end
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
        for _, event in EVENTS do
            node.handlers[event] = nil
            local disconnect = node.disconnects[event]
            if disconnect then
                node.disconnects[event] = nil
                disconnect()
            end
        end
        for _, entry in ipairs(node.children) do release(entry.node) end
        host.destroy(node.raw)
    end
    local function patch(node: any, spec: any, parent: any, order: number): any
        if node and node.kind ~= spec.kind then
            release(node)
            node = nil
        end
        if not node then
            node = {kind = spec.kind, raw = host.create(spec.kind, parent), children = {}, handlers = {}, disconnects = {}}
        end
        host.update(node.raw, spec, order)
        for _, event in EVENTS do
            local handler = spec.handlers[event]
            node.handlers[event] = handler
            if handler and not node.disconnects[event] then
                node.disconnects[event] = host.connect(node.raw, event, function(...: any)
                    local current = node.handlers[event]
                    if current then current(...) end
                end)
            elseif not handler and node.disconnects[event] then
                local disconnect = node.disconnects[event]
                node.disconnects[event] = nil
                disconnect()
            end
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

    local function makeSurface(name: string): any
        local surface = brand("Surface", {identity = newproxy(false)})
        surfaceMeta[surface] = {name = name, displayOrder = 0, resetOnSpawn = false}
        return surface
    end
    api.surface = function(_: any): any return makeSurface("PristineUI") end
    api.surface_named = function(_: any, name: string): any return makeSurface(name) end
    local function setSurfaceCfg(surface: any, key: string, value: any): any
        local cfg: any = surfaceMeta[surface]
        cfg[key] = value
        local mount = surfaces[surface]
        if mount and mount.screen and host.updateScreen then host.updateScreen(mount.screen, cfg) end
        return surface
    end
    api.display_order = function(surface: any, order: number): any
        return setSurfaceCfg(surface, "displayOrder", math.clamp(order, -2147483648, 2147483647))
    end
    api.reset_on_spawn = function(surface: any, reset: boolean): any
        return setSurfaceCfg(surface, "resetOnSpawn", reset)
    end
    api.is_mounted = function(surface: any): boolean
        return surfaces[surface] ~= nil
    end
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
            mount.screen = host.screen(surfaceMeta[surface])
            if not mount.screen then return false end
        end
        mount.root = patch(mount.root, spec, mount.screen, 1)
        return true
    end
    api.mount_state = function(surface: any, state: any, render: (any) -> any): () -> ()
        local unmount = api.mount(surface)
        local token = newproxy(false)
        local active = true
        local rendering = false
        local dirty = false
        local function refresh()
            if not active then return end
            dirty = true
            if rendering then return end
            rendering = true
            local passes = 0
            local ok, err = pcall(function()
                while dirty and active do
                    dirty = false
                    passes += 1
                    assert(passes <= 32, "UI state update loop exceeded limit")
                    api.update(surface, render(atom_values[state]))
                end
            end)
            rendering = false
            if not ok then error(err, 0) end
        end
        local watchers = atom_watchers[state]
        if not watchers then
            watchers = {}
            atom_watchers[state] = watchers
        end
        watchers[token] = refresh
        local function dispose()
            if not active then return end
            active = false
            local current = atom_watchers[state]
            if current then
                current[token] = nil
                if next(current) == nil then atom_watchers[state] = nil end
            end
            unmount()
        end
        local ok, err = pcall(refresh)
        if not ok then
            dispose()
            error(err, 0)
        end
        return dispose
    end
    return table.freeze(api)
end)(ui_host, atom_values, atom_watchers)
