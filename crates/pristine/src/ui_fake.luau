local ui_host = (function()
    local stats = {created = 0, destroyed = 0, connected = 0, disconnected = 0}
    local live: {[number]: any} = {}
    local function create(kind: string, parent: any): any
        stats.created += 1
        local raw = {id = stats.created, kind = kind, parent = parent}
        live[raw.id] = raw
        return raw
    end
    local ready = true
    return {
        stats = stats, live = live,
        setReady = function(value: boolean) ready = value end,
        screen = function(cfg: any): any
            if not ready then return nil end
            local s = create("screen", nil)
            if cfg then
                s.name = cfg.name
                s.displayOrder = cfg.displayOrder
                s.resetOnSpawn = cfg.resetOnSpawn
            end
            return s
        end,
        updateScreen = function(screen: any, cfg: any)
            screen.name = cfg.name
            screen.displayOrder = cfg.displayOrder
            screen.resetOnSpawn = cfg.resetOnSpawn
        end,
        create = create,
        update = function(raw: any, spec: any, order: number)
            raw.name = if spec.name ~= nil then spec.name else spec.kind
            raw.text = spec.text
            raw.order = order
            raw.padding = spec.padding.top
            raw.paddingEdges = spec.padding
            raw.gap = spec.gap
            raw.size = spec.size
            raw.spacerSize = spec.spacerSize
            raw.position = spec.position
            raw.anchor = spec.anchor
            raw.visible = spec.visible
            raw.zIndex = spec.zIndex
            raw.clips = spec.clips
            raw.background = spec.background
            raw.corner = spec.corner
            if spec.stroke then
                if not raw.stroke then raw.stroke = {} end
                raw.stroke.name = if spec.strokeName ~= nil then spec.strokeName else "UIStroke"
                raw.stroke.color = spec.stroke.color
                raw.stroke.thickness = spec.stroke.thickness
                raw.stroke.transparency = spec.stroke.transparency
                raw.stroke.mode = spec.stroke.mode
                raw.stroke.position = spec.stroke.position
            else
                raw.stroke = nil
            end
            raw.textColor = spec.textColor
            raw.textSize = spec.textSize
            raw.font = spec.font
            raw.textAlign = spec.textAlign
            raw.textYAlign = spec.textYAlign
            raw.textWrapped = spec.textWrapped
            raw.textScaled = spec.textScaled
            raw.textTransparency = spec.textTransparency
            raw.image = spec.image
            raw.imageColor = spec.imageColor
            raw.imageTransparency = spec.imageTransparency
            raw.scaleType = spec.scaleType
            raw.groupTransparency = spec.groupTransparency
            raw.alignH = spec.alignH
            raw.alignV = spec.alignV
            raw.placeholder = spec.placeholder
            raw.value = spec.value
            raw.clearOnFocus = spec.clearOnFocus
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
