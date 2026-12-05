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

    api.box = function(_: any) return view("box", "") end
    api.row = function(_: any) return view("row", "") end
    api.column = function(_: any) return view("column", "") end
    api.scroll = function(_: any) return view("scroll", "") end
    api.canvas = function(_: any) return view("canvas", "") end
    api.text = function(_: any, label: string) return view("text", label) end
    api.button = function(_: any, label: string) return view("button", label) end
    api.text_input = function(_: any, placeholder: string)
        return withField(view("text_input", ""), "placeholder", placeholder)
    end
    api.image = function(_: any, uri: string)
        return withField(view("image", ""), "image", uri)
    end
    api.image_url = function(_: any, uri: string)
        return withField(view("image", ""), "image", uri)
    end
    api.image_button = function(_: any, uri: string)
        return withField(view("image_button", ""), "image", uri)
    end
    api.spacer = function(_: any, width: number, height: number)
        return view("spacer", "", table.freeze({math.clamp(width, 0, 4096), math.clamp(height, 0, 4096)}))
    end

    api.name = function(base: any, value: string): any return withField(base, "name", value) end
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
    api.padding = function(base: any, pixels: number): any
        local p = math.clamp(pixels, 0, 1024)
        return withField(base, "padding", table.freeze({top = p, right = p, bottom = p, left = p}))
    end
    api.padding_xy = function(base: any, x: number, y: number): any
        local px, py = math.clamp(x, 0, 1024), math.clamp(y, 0, 1024)
        return withField(base, "padding", table.freeze({top = py, right = px, bottom = py, left = px}))
    end
    api.padding_edges = function(base: any, top: number, right: number, bottom: number, left: number): any
        return withField(base, "padding", table.freeze({
            top = math.clamp(top, 0, 1024),
            right = math.clamp(right, 0, 1024),
            bottom = math.clamp(bottom, 0, 1024),
            left = math.clamp(left, 0, 1024),
        }))
    end
    api.gap = function(base: any, pixels: number): any
        return withField(base, "gap", math.clamp(pixels, 0, 1024))
    end
    api.size = function(base: any, value: any): any return withField(base, "size", value) end
    api.position = function(base: any, value: any): any return withField(base, "position", value) end
    api.anchor = function(base: any, value: any): any return withField(base, "anchor", value) end
    api.visible = function(base: any, value: boolean): any return withField(base, "visible", value) end
    api.z_index = function(base: any, value: number): any return withField(base, "zIndex", value) end
    api.clips = function(base: any, value: boolean): any return withField(base, "clips", value) end
    api.background = function(base: any, color: any, transparency: number): any
        return withField(base, "background", table.freeze({color = color, transparency = math.clamp(transparency, 0, 1)}))
    end
    api.corner = function(base: any, radius: any): any return withField(base, "corner", radius) end
    api.stroke = function(base: any, color: any, thickness: number, transparency: number, mode: any, position: any): any
        return withField(base, "stroke", table.freeze({
            color = color,
            thickness = math.max(thickness, 0),
            transparency = math.clamp(transparency, 0, 1),
            mode = mode,
            position = position,
        }))
    end
    api.stroke_name = function(base: any, value: string): any return withField(base, "strokeName", value) end
    api.text_color = function(base: any, color: any): any return withField(base, "textColor", color) end
    api.text_size = function(base: any, size: number): any return withField(base, "textSize", math.clamp(size, 1, 100)) end
    api.font = function(base: any, font: any): any return withField(base, "font", font) end
    api.text_align = function(base: any, align: any): any return withField(base, "textAlign", align) end
    api.text_y_align = function(base: any, align: any): any return withField(base, "textYAlign", align) end
    api.text_wrapped = function(base: any, wrapped: boolean): any return withField(base, "textWrapped", wrapped) end
    api.text_scaled = function(base: any, scaled: boolean): any return withField(base, "textScaled", scaled) end
    api.text_transparency = function(base: any, transparency: number): any
        return withField(base, "textTransparency", math.clamp(transparency, 0, 1))
    end
    api.image_color = function(base: any, color: any): any return withField(base, "imageColor", color) end
    api.image_transparency = function(base: any, transparency: number): any
        return withField(base, "imageTransparency", math.clamp(transparency, 0, 1))
    end
    api.scale_type = function(base: any, mode: any): any return withField(base, "scaleType", mode) end
    api.group_transparency = function(base: any, transparency: number): any
        return withField(base, "groupTransparency", math.clamp(transparency, 0, 1))
    end
    api.align_h = function(base: any, align: any): any return withField(base, "alignH", align) end
    api.align_v = function(base: any, align: any): any return withField(base, "alignV", align) end
    api.value = function(base: any, textValue: string): any return withField(base, "value", textValue) end
    api.clear_on_focus = function(base: any, clear: boolean): any return withField(base, "clearOnFocus", clear) end

    local function withHandler(base: any, event: string, handler: any): any
        local handlers = table.clone(base.handlers)
        handlers[event] = handler
        return withField(base, "handlers", table.freeze(handlers))
    end
    api.on_input = function(base: any, handler: any): any return withHandler(base, "input", handler) end
    api.on_click = function(base: any, handler: any): any return withHandler(base, "click", handler) end
    api.on_hover = function(base: any, handler: any): any return withHandler(base, "hover", handler) end
    api.on_press = function(base: any, handler: any): any return withHandler(base, "press", handler) end
    api.on_text_change = function(base: any, handler: any): any return withHandler(base, "text_change", handler) end
    api.on_submit = function(base: any, handler: any): any return withHandler(base, "submit", handler) end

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
    api.display_order = function(surface: any, order: number): any
        local cfg = surfaceMeta[surface]
        cfg.displayOrder = math.clamp(order, -2147483648, 2147483647)
        local mount = surfaces[surface]
        if mount and mount.screen and host.updateScreen then host.updateScreen(mount.screen, cfg) end
        return surface
    end
    api.reset_on_spawn = function(surface: any, reset: boolean): any
        local cfg = surfaceMeta[surface]
        cfg.resetOnSpawn = reset
        local mount = surfaces[surface]
        if mount and mount.screen and host.updateScreen then host.updateScreen(mount.screen, cfg) end
        return surface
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
