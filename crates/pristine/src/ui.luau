-- Immutable layout descriptions are separate from live nodes owned by a mount.
local ui_runtime = (function(host: any, atom_values: any, atom_watchers: any)
    local api: any = {}
    local brands: {[any]: string} = setmetatable({}, {__mode = "k"}) :: any
    local surfaces: {[any]: any} = setmetatable({}, {__mode = "k"}) :: any
    local surfaceMeta: {[any]: {name: string, displayOrder: number, resetOnSpawn: boolean, fullBleed: boolean?}} = setmetatable({}, {__mode = "k"}) :: any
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
    api.keyed_rows = function(base: any, none: any, items: {any}, key: (any) -> any, render: (any) -> any): any
        local children = table.clone(base.children)
        for _, stored in ipairs(items) do
            local item = if stored == none then nil else stored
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
    api.max_size = function(base: any, width: number, height: number): any
        return withField(base, "maxSize", table.freeze({width,height}))
    end
    api.text_limits = function(base: any, lo: number, hi: number): any
        return withField(base, "textLimits", table.freeze({lo,hi}))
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
        name = "name", size = "size", position = "position", anchor = "anchor", aspect_ratio = "aspect",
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
        fade = {"fade", 0, 10},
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

    -- Validate the complete immutable description before touching the live
    -- tree. A repeated key or an excessive tree leaves the last frame intact.
    local function supportsText(kind: string): boolean
        return kind == "text" or kind == "button" or kind == "text_input"
    end
    type ViewSpec = {
        kind: string, fade: number?, aspect: number?, maxSize: {number}?,
        textLimits: {number}?, textScaled: boolean?,
        children: {{key: (number | string)?, view: ViewSpec}},
    }
    local function validTree(root: ViewSpec): boolean
        local remaining = 8192
        local function visit(spec: ViewSpec, depth: number): boolean
            remaining -= 1
            if remaining < 0 or depth > 96 then return false end
            if spec.fade and spec.kind ~= "canvas" then return false end
            if spec.aspect and not (spec.aspect >= 0.001 and spec.aspect <= 1000) then return false end
            if spec.maxSize and (spec.maxSize[1] < 1 or spec.maxSize[2] < 1) then return false end
            if spec.textLimits then
                if not supportsText(spec.kind) then return false end
                local lo, hi = spec.textLimits[1], spec.textLimits[2]
                if not spec.textScaled or lo < 1 or hi < lo or hi > 100 then return false end
            end
            local seen: {[number | string]: boolean} = {}
            for _, entry in ipairs(spec.children) do
                if entry.key ~= nil then
                    if seen[entry.key] then return false end
                    seen[entry.key] = true
                end
                if not visit(entry.view, depth + 1) then return false end
            end
            return true
        end
        return visit(root,1)
    end

    local function stopMotion(node: any)
        local motion: {cancel: (() -> ())?}? = node.motion
        node.motion = nil
        if motion and motion.cancel then motion.cancel() end
    end
    local function animate(node: any, entering: boolean, target: number, done: (() -> ())?)
        stopMotion(node)
        local motion: any = {}
        node.motion = motion
        motion.cancel = host.fade(node.raw,entering,target,node.duration,function()
            -- A cancelled Tween.Completed can already be in the event queue.
            if node.motion ~= motion then return end
            node.motion = nil
            if done then done() end
        end)
    end
    local function disconnect(node: any, event: string)
        local listener = node.listeners[event]
        node.handlers[event], node.listeners[event] = nil, nil
        if listener then listener.stop() end
    end
    local function silence(node: any)
        for _, event in EVENTS do disconnect(node,event) end
        for _, entry in ipairs(node.children) do silence(entry.node) end
    end
    local function unretire(mount: any, node: any)
        if node.retired then
            node.retired = false
            mount.fading -= 1
            mount.parked -= node.weight
        end
    end
    local function release(mount: any, node: any)
        if not mount.nodes[node] then return end
        mount.nodes[node] = nil
        unretire(mount,node)
        stopMotion(node)
        for _, event in EVENTS do disconnect(node,event) end
        for _, entry in ipairs(node.children) do release(mount,entry.node) end
        for _, retired in node.exiting do
            release(mount,retired)
        end
        host.destroy(node.raw)
    end
    local function clear(mount: any)
        local stopSize: (() -> ())? = mount.stopSize
        if stopSize then stopSize(); mount.stopSize = nil end
        mount.current = false
        if mount.root then release(mount,mount.root); mount.root = nil end
        -- A throwing host method may have created a partial subtree which
        -- was never published into its parent's child list.
        for node in mount.nodes do release(mount,node) end
        if mount.screen then
            local screen = mount.screen
            mount.screen = nil
            host.destroy(screen)
        end
        mount.fading, mount.parked = 0, 0
    end
    local function retire(mount: any, parent: any, key: any, node: any)
        -- Limit both exit roots and their combined descendants. A row can
        -- itself contain a long list, including already-accounted exits.
        if node.duration <= 0 or mount.fading >= 64 or mount.parked + node.weight > 2048 then
            release(mount,node)
            return
        end
        -- Exiting views stop accepting events immediately. A key can be
        -- reclaimed mid-exit, retaining its raw instances and current alpha.
        silence(node)
        parent.exiting[key] = node
        mount.fading += 1
        node.retired = true
        mount.parked += node.weight
        animate(node,false,1,function()
            if parent.exiting[key] == node then
                parent.exiting[key] = nil
                release(mount,node)
            end
        end)
    end
    local function patch(mount: any, node: any, spec: any, parent: any, order: number, returning: boolean): any
        if node and node.kind ~= spec.kind then
            release(mount,node)
            node = nil
        end
        local fresh = node == nil
        if fresh then
            node = {kind=spec.kind, raw=host.create(spec.kind,parent), children={}, handlers={}, listeners={}, exiting={}}
            mount.nodes[node] = true
        end
        local target = spec.groupTransparency or 0
        node.duration = spec.fade or 0
        local restart = node.duration > 0 and (fresh or returning or node.target ~= target)
        if node.duration == 0 then stopMotion(node) end
        node.target = target
        host.update(node.raw,spec,order,restart or node.motion ~= nil)
        if restart then animate(node,fresh,target,nil) end
        for _, event in EVENTS do
            local handler = spec.handlers[event]
            node.handlers[event] = handler
            if handler and not node.listeners[event] then
                local listener: any = {}
                listener.stop = host.connect(node.raw,event,function(...: any)
                    -- An event queued before unmount or a key's exit cannot
                    -- invoke the handler of a later connection on this node.
                    if node.listeners[event] ~= listener or not mount.active or not mount.current
                        or mount.drawing or not host.attached(mount.screen) then return end
                    local current: ((...any) -> ())? = node.handlers[event]
                    if current then current(...) end
                end)
                node.listeners[event] = listener
            elseif not handler and node.listeners[event] then
                disconnect(node,event)
            end
        end

        local keyed: {[any]: any} = {}
        local positional: {any} = {}
        for _, entry in ipairs(node.children) do
            if entry.key ~= nil then keyed[entry.key] = entry.node
            else table.insert(positional,entry.node) end
        end
        local nextChildren: {any} = {}
        local index = 0
        node.weight = 1
        for i, entry in ipairs(spec.children) do
            local prior
            local resumed = false
            if entry.key ~= nil then
                prior = keyed[entry.key]
                keyed[entry.key] = nil
                if not prior and node.exiting[entry.key] then
                    prior = node.exiting[entry.key]
                    node.exiting[entry.key] = nil
                    unretire(mount,prior)
                    resumed = true
                end
            else
                index += 1
                prior = positional[index]
            end
            local child = patch(mount,prior,entry.view,node.raw,i,resumed)
            node.weight += child.weight
            table.insert(nextChildren,{key=entry.key,node=child})
        end
        for key, removed in keyed do retire(mount,node,key,removed) end
        for i = index + 1, #positional do release(mount,positional[i]) end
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
        if mount and mount.screen then
            local updateScreen: ((any, any) -> ())? = host.updateScreen
            if updateScreen then updateScreen(mount.screen, cfg) end
        end
        return surface
    end
    api.display_order = function(surface: any, order: number): any
        return setSurfaceCfg(surface, "displayOrder", math.clamp(order, -2147483648, 2147483647))
    end
    api.reset_on_spawn = function(surface: any, reset: boolean): any
        return setSurfaceCfg(surface, "resetOnSpawn", reset)
    end
    api.full_bleed = function(surface: any, enabled: boolean): any
        return setSurfaceCfg(surface, "fullBleed", enabled)
    end
    api.is_mounted = function(surface: any): boolean
        return surfaces[surface] ~= nil
    end
    api.is_current = function(surface: any): boolean
        local mount = surfaces[surface]
        return mount ~= nil and mount.current and host.attached(mount.screen)
    end
    api.mount = function(surface: any): () -> ()
        assert(not surfaces[surface], "UI surface already mounted")
        local mount: any = {active=true,current=false,drawing=false,nodes={},fading=0,parked=0}
        surfaces[surface] = mount
        return function()
            if not mount.active then return end
            mount.active = false
            surfaces[surface] = nil
            if not mount.drawing then clear(mount) end
        end
    end
    -- Screen creation can also come from a direct update between detach
    -- and the deferred ancestry callback. Whichever path wins must own the
    -- new screen's size listener, even if the atom never changes again.
    local function ensureScreen(surface: any, mount: any): boolean
        if not mount.screen then mount.screen = host.screen(surfaceMeta[surface]) end
        if not mount.screen then return false end
        if mount.onResize and not mount.stopSize then
            mount.stopSize = host.watchSize(mount.screen,mount.onResize)
        end
        return true
    end
    api.update = function(surface: any, spec: any): boolean
        local mount = surfaces[surface]
        if not mount or mount.drawing then return false end
        mount.current = false
        local valid = validTree(spec)
        mount.drawing = true
        local ok, err = pcall(function(): boolean
            if mount.screen and not host.attached(mount.screen) then clear(mount) end
            if not valid or not ensureScreen(surface,mount) then return false end
            mount.root = patch(mount,mount.root,spec,mount.screen,1,false)
            return true
        end)
        mount.drawing = false
        if not ok or not mount.active then
            clear(mount)
            if not ok then error(err,0) end
            return false
        end
        mount.current = err == true
        return mount.current
    end
    local function reactive(surface: any, state: any, render: any, sized: boolean): () -> ()
        local unmount = api.mount(surface)
        local mount = surfaces[surface]
        local stopWatching: (() -> ())? = nil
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
                    -- Invalidate before invoking application code. A render
                    -- failure must suspend handlers on the previous frame.
                    mount.current = false
                    dirty = false
                    passes += 1
                    assert(passes <= 32, "UI state update loop exceeded limit")
                    if sized then
                        -- Measure the actual ScreenGui after Roblox applies
                        -- insets. Keep one subscription per live screen.
                        if mount.screen and not host.attached(mount.screen) then clear(mount) end
                        if ensureScreen(surface,mount) then
                            local w,h = host.size(mount.screen)
                            if w > 0 and h > 0 then api.update(surface, render(atom_values[state],w,h)) end
                        end
                    else
                        api.update(surface, render(atom_values[state]))
                    end
                end
            end)
            rendering = false
            if not ok then
                if active and mount.screen and not host.attached(mount.screen) then clear(mount) end
                error(err, 0)
            end
        end
        if sized then mount.onResize = refresh end
        local watchers = atom_watchers[state]
        if not watchers then
            watchers = {}
            atom_watchers[state] = watchers
        end
        watchers[token] = refresh
        local function dispose()
            if not active then return end
            active = false
            mount.onResize = nil
            if stopWatching then stopWatching(); stopWatching = nil end
            local current = atom_watchers[state]
            if current then
                current[token] = nil
                if next(current) == nil then atom_watchers[state] = nil end
            end
            unmount()
        end
        local ok, err = pcall(function()
            stopWatching = host.watchGui(function() return mount.screen end,function()
                if active then refresh() end
            end)
            refresh()
            return true
        end)
        if not ok then
            dispose()
            error(err, 0)
        end
        return dispose
    end
    api.mount_state = function(surface: any, state: any, render: (any) -> any): () -> ()
        return reactive(surface,state,render,false)
    end
    api.mount_sized = function(surface: any, state: any, render: (any,number,number) -> any): () -> ()
        return reactive(surface,state,render,true)
    end
    return table.freeze(api)
end)(ui_host, atom_values, atom_watchers)
