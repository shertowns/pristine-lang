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
        screen = function(): any return if ready then create("screen", nil) else nil end,
        create = create,
        update = function(raw: any, label: string, order: number, padding: number)
            raw.text = label
            raw.order = order
            raw.padding = padding
        end,
        connect = function(raw: any, invoke: () -> ()): () -> ()
            stats.connected += 1
            raw.input = invoke
            return function()
                assert(raw.input)
                raw.input = nil
                stats.disconnected += 1
            end
        end,
        destroy = function(raw: any)
            assert(live[raw.id] and not raw.input)
            live[raw.id] = nil
            stats.destroyed += 1
        end,
    }
end)()
