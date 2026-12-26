local function wire_server_events(resolve: () -> any, encode: (any) -> buffer, receive: any, engine: any)
    return {
        sendTo = function(player: any, request: any): true
            engine.fireClient(resolve(), player, encode(request))
            return true
        end,
        listen = function(notify: (any, any) -> ())
            local connection = receive(resolve(), os.clock, function(_id: number, req: any, raw: any)
                local player = engine.wrap(raw)
                if player and engine.valid(player, "Player") then notify(player, req) end
            end)
            return function() connection:Disconnect() end
        end,
    }
end
