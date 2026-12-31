--@helper signals
-- The registry holds live callbacks in registration order. IDs stay private.
type SignalHandler = (...any) -> ()
local signals: {[string]: {next_id: number, firing: boolean, handlers: {[number]: SignalHandler?}}} = {}
--@helper signal_connect signals
local function signal_connect(name: string, handler: SignalHandler): () -> ()
    local signal = signals[name]
    if not signal then
        signal = {next_id = 1, firing = false, handlers = {}}
        signals[name] = signal
    end
    local id = signal.next_id
    assert(id <= 9007199254740991, "signal connection IDs exhausted")
    signal.next_id += 1
    signal.handlers[id] = handler
    return function() signal.handlers[id] = nil end
end
--@helper signal_emit signals
local function signal_emit(name: string, ...: any): true
    local signal = signals[name]
    if signal then
        assert(not signal.firing, "R0005: recursive signal emission")
        signal.firing = true
        local ok, err = pcall(function(...: any)
            local order = {}
            for id in signal.handlers do table.insert(order, id) end
            table.sort(order)
            for _, id in order do
                local handler: SignalHandler? = signal.handlers[id]
                if handler then handler(...) end
            end
        end, ...)
        signal.firing = false
        if not ok then error(err, 0) end
    end
    return true
end
