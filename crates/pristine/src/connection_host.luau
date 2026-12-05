local task_state: any = (function()
    local kinds: {[any]: number | string} = setmetatable({}, {__mode = "k"}) :: any
    local drops: {[any]: () -> ()} = setmetatable({}, {__mode = "k"}) :: any
    local function guarded(body: () -> any, cleanup: () -> ()): any
        local ok, value = pcall(body)
        local released, fault = pcall(function() cleanup(); return true end)
        if not released then
            if ok and type(value) == "table" and drops[value] then
                local release = drops[value]
                drops[value] = nil
                pcall(release)
            end
            error(fault, 0)
        end
        if not ok then error(value, 0) end
        return value
    end
    local function issue(disconnect: () -> ()): any
        local handle: any = {}
        local function consume()
            assert(kinds[handle] ~= nil, "owner already consumed")
            kinds[handle] = nil
            drops[handle] = nil
        end
        local function cleanup()
            if kinds[handle] ~= nil then
                consume()
                disconnect()
            end
        end
        kinds[handle] = "connection"
        drops[handle] = cleanup
        handle.close = function() consume(); disconnect() end
        handle.drop = cleanup
        handle.withOwner = function(run: () -> any): any return guarded(run, cleanup) end
        handle.take = function() consume(); return disconnect end
        handle.move = function() consume(); return issue(disconnect) end
        table.freeze(handle)
        return handle
    end
    return {
        connection = issue,
        valid = function(handle: any, kind: number | string): boolean return kinds[handle] == kind end,
        withPayload = function(value: any, body: (any) -> any): any
            return guarded(function() return body(value) end, function()
                local release = if type(value) == "table" then drops[value] else nil
                if release then drops[value] = nil; release() end
            end)
        end,
        subscribe = function(register: (any) -> () -> (), callback: any, lifetime: any?): () -> ()
            local connected, running = true, 0
            local function release()
                if not connected and running == 0 then
                    callback = nil
                    local owner = lifetime
                    lifetime = nil
                    if owner then owner.close() end
                end
            end
            local function invoke(...: any)
                if not connected then return end
                running += 1
                local args = table.pack(...)
                guarded(function() return callback(table.unpack(args, 1, args.n)) end, function()
                    running -= 1
                    release()
                end)
            end
            local ok, remove = pcall(register, invoke)
            if not ok then
                connected = false
                guarded(function() error(remove, 0) end, release)
            end
            return function()
                if connected then
                    connected = false
                    guarded(remove :: any, release)
                end
            end
        end,
        engine = function(call: () -> any): any return call() end,
    }
end)()
