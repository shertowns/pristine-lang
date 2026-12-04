-- Only compiler-issued callable objects have a registered signature.
local function callable_body(value: any, bound: number): any
    local id = nominal_types[value]
    assert(id ~= nil and callable_bounds[bound][id], "E0301: invalid callable")
    return value.invoke
end

-- The registry holds live callbacks in registration order. IDs stay private.
local signals: {[string]: {next_id: number, firing: boolean, handlers: {[number]: any}}} = {}
local function signal_connect(name: string, handler: any): () -> ()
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
                local handler = signal.handlers[id]
                if handler then handler(...) end
            end
        end, ...)
        signal.firing = false
        if not ok then error(err, 0) end
    end
    return true
end
