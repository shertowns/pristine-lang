-- Headless runs have one realm. Hold each connection until its owner
-- disconnects and validate outbound frames without echoing them locally.
local function wire_model_events(send: (any) -> true)
    local listeners: {[{}]: any} = {}
    return {
        listen = function(notify: any): () -> ()
            local key = {}
            listeners[key] = notify
            return function() listeners[key] = nil end
        end,
        sendTo = function(_player: any, request: any): true
            return send(request)
        end,
    }
end
