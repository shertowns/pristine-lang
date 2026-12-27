local ui_host = (function()
    local stats = {created = 0, destroyed = 0, connected = 0, disconnected = 0}
    local live: {[number]: any} = {}
    local function create(kind: string, parent: any): any
        stats.created += 1
        local raw = {id = stats.created, kind = kind, parent = parent}
        live[raw.id] = raw
        return raw
    end
    local COPY_KEYS: {string} = {
        "text", "gap", "size", "aspect", "maxSize", "textLimits", "spacerSize", "position", "anchor", "visible", "zIndex", "clips",
        "background", "corner", "textColor", "textSize", "font", "textAlign", "textYAlign",
        "textWrapped", "textScaled", "textTransparency", "image", "imageColor", "imageTransparency",
        "scaleType", "groupTransparency", "alignH", "alignV", "placeholder", "value", "clearOnFocus",
    }
    local STROKE_KEYS: {string} = {"color", "thickness", "transparency", "mode", "position"}
    local function updateScreen(screen: any, cfg: any)
        screen.name = cfg.name
        screen.displayOrder = cfg.displayOrder
        screen.resetOnSpawn = cfg.resetOnSpawn
        screen.fullBleed = cfg.fullBleed == true
    end
    local width,height = 1280,720
    local sizing: {[any]: () -> ()} = {}
    local ready = true
    local observers: {[any]: () -> ()} = {}
    local tweens: {[any]: any} = {}
    local function watchGui(_getScreen: () -> any, refresh: () -> ()): () -> ()
        local token = newproxy(false)
        observers[token] = refresh
        return function() observers[token] = nil end
    end
    local function notify()
        for _, fn in table.clone(observers) do fn() end
    end
    local function fade(raw: any, entering: boolean, target: number, duration: number, done: () -> ()): () -> ()
        if entering then raw.groupTransparency = 1 end
        local motion = {from=raw.groupTransparency or 0, target=target, duration=duration, time=0, finish=done}
        tweens[raw] = motion
        return function()
            if tweens[raw] == motion then tweens[raw] = nil end
        end
    end
    local function advance(seconds: number)
        assert(seconds >= 0 and seconds < math.huge)
        for raw, tween in table.clone(tweens) do
            if tweens[raw] == tween then
                tween.time += seconds
                local t = math.min(tween.time / tween.duration,1)
                raw.groupTransparency = tween.from + (tween.target - tween.from) * (t * (2-t))
                if t == 1 then
                    tweens[raw] = nil
                    tween.finish()
                end
            end
        end
    end
    return {
        stats = stats, live = live,
        size = function(_screen: any) return width,height end,
        watchSize = function(screen: any, refresh: () -> ())
            assert(not sizing[screen])
            sizing[screen] = refresh
            return function() sizing[screen] = nil end
        end,
        sizing = sizing,
        setSize = function(w: number, h: number)
            if width == w and height == h then return end
            width,height = w,h
            for _, fn in table.clone(sizing) do fn() end
        end,
        watchGui = watchGui, observers = observers, tweens = tweens, fade = fade, advance = advance,
        attached = function(screen: any): boolean return ready and screen ~= nil and not screen.detached end,
        setReady = function(value: boolean)
            if ready ~= value then ready = value; notify() end
        end,
        detach = function(screen: any)
            screen.detached = true
            notify()
        end,
        screen = function(cfg: any): any
            if not ready then return nil end
            local s = create("screen", nil)
            if cfg then updateScreen(s, cfg) end
            return s
        end,
        updateScreen = updateScreen,
        create = create,
        update = function(raw: any, spec: any, order: number, moving: boolean)
            raw.name = if spec.name ~= nil then spec.name else spec.kind
            raw.order = order
            raw.padding = spec.padding.top
            raw.paddingEdges = spec.padding
            for _, k in COPY_KEYS do
                if k ~= "groupTransparency" or not moving then raw[k] = spec[k] end
            end
            if spec.stroke then
                if not raw.stroke then raw.stroke = {} end
                raw.stroke.name = if spec.strokeName ~= nil then spec.strokeName else "UIStroke"
                for _, k in STROKE_KEYS do raw.stroke[k] = spec.stroke[k] end
            else
                raw.stroke = nil
            end
        end,
        connect = function(raw: any, event: string, invoke: (...any) -> ()): () -> ()
            stats.connected += 1
            raw[event] = invoke
            return function()
                assert(raw[event])
                raw[event] = nil
                stats.disconnected += 1
            end
        end,
        destroy = function(raw: any)
            assert(live[raw.id] and not raw.input and not raw.click and not raw.hover and not raw.press and not raw.text_change and not raw.submit)
            live[raw.id] = nil
            stats.destroyed += 1
        end,
    }
end)()
