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
        "text", "gap", "size", "spacerSize", "position", "anchor", "visible", "zIndex", "clips",
        "background", "corner", "textColor", "textSize", "font", "textAlign", "textYAlign",
        "textWrapped", "textScaled", "textTransparency", "image", "imageColor", "imageTransparency",
        "scaleType", "groupTransparency", "alignH", "alignV", "placeholder", "value", "clearOnFocus",
    }
    local STROKE_KEYS: {string} = {"color", "thickness", "transparency", "mode", "position"}
    local function updateScreen(screen: any, cfg: any)
        screen.name = cfg.name
        screen.displayOrder = cfg.displayOrder
        screen.resetOnSpawn = cfg.resetOnSpawn
    end
    local ready = true
    return {
        stats = stats, live = live,
        setReady = function(value: boolean) ready = value end,
        screen = function(cfg: any): any
            if not ready then return nil end
            local s = create("screen", nil)
            if cfg then updateScreen(s, cfg) end
            return s
        end,
        updateScreen = updateScreen,
        create = create,
        update = function(raw: any, spec: any, order: number)
            raw.name = if spec.name ~= nil then spec.name else spec.kind
            raw.order = order
            raw.padding = spec.padding.top
            raw.paddingEdges = spec.padding
            for _, k in COPY_KEYS do raw[k] = spec[k] end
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
